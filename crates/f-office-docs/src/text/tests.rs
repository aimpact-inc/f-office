//! Tests of the text places, units, hit test, boxes, copy text and search, on text maps built
//! by hand: each character a cluster of 5 points unless a test says otherwise, each line 10
//! points high.

use f_office::{
    CellPlace, EndHyphen, Length, LineTextEnd, LineTurn, StoryParagraph, TextCluster, TextLine,
    TextStory,
};
use f_office_paint::Turn;

use super::{PageBox, ReadingParagraph, StoryOffset, TextPlace, TextRange, Texts, Unit, Words};

const BODY: TextStory = TextStory::Body;

/// The first paragraph of the body, which wraps after "world ".
const WRAPPED: &str = "Hello world again";

pub(crate) fn pt(points: i64) -> Length {
    Length::from_points(points).unwrap()
}

/// A cluster for each span of `spans` in visual order from `left`: its bytes and its width.
fn clusters(spans: &[(u32, u32, i64)], left: i64) -> Vec<TextCluster> {
    let mut x = left;
    spans
        .iter()
        .map(|&(start, end, width)| {
            let cluster = TextCluster {
                start,
                end,
                left: pt(x),
                right: pt(x + width),
            };
            x += width;
            cluster
        })
        .collect()
}

/// A span of 5 points for each character of `text` in `from..to`, in the order of the text.
pub(crate) fn chars(text: &str, from: usize, to: usize) -> Vec<(u32, u32, i64)> {
    text.char_indices()
        .filter(|&(at, _)| from <= at && at < to)
        .map(|(at, ch)| {
            let start = u32::try_from(at).unwrap();
            (start, start + u32::try_from(ch.len_utf8()).unwrap(), 5)
        })
        .collect()
}

/// A line of paragraph `paragraph` of `story` with the clusters of `spans` from `left`, its
/// box from `top`, ending as `ends` says, in a column of 200 points from `left`.
pub(crate) fn line(
    (story, paragraph): (TextStory, usize),
    spans: &[(u32, u32, i64)],
    (left, top): (i64, i64),
    ends: LineTextEnd,
) -> TextLine {
    TextLine {
        story,
        paragraph,
        start: spans.iter().map(|span| span.0).min().unwrap_or(0),
        end: spans.iter().map(|span| span.1).max().unwrap_or(0),
        top: pt(top),
        height: pt(10),
        baseline: pt(8),
        left: pt(left),
        column: (pt(left), pt(left + 200)),
        cell: None,
        cell_frame: None,
        clusters: clusters(spans, left),
        ends,
        hyphen: None,
        turn: None,
    }
}

pub(crate) fn paragraph(text: &str) -> StoryParagraph {
    StoryParagraph {
        text: text.to_owned(),
        ..StoryParagraph::default()
    }
}

/// One page in two columns: on the left, [`WRAPPED`] in two lines from 72 points and "Next"
/// below them, and on the right, "Right" at the height of the first line from 300 points; a
/// header "Head" above them.
fn columns() -> Texts {
    let header = TextStory::Header { page: 0 };
    let mut texts = Texts::new(1);
    texts.set_story(
        BODY,
        vec![paragraph(WRAPPED), paragraph("Next"), paragraph("Right")],
    );
    texts.set_story(header, vec![paragraph("Head")]);
    let lines = [
        line(
            (header, 0),
            &chars("Head", 0, 4),
            (72, 40),
            LineTextEnd::Paragraph,
        ),
        line(
            (BODY, 0),
            &chars(WRAPPED, 0, 12),
            (72, 100),
            LineTextEnd::Wrap,
        ),
        line(
            (BODY, 0),
            &chars(WRAPPED, 12, 17),
            (72, 110),
            LineTextEnd::Paragraph,
        ),
        line(
            (BODY, 1),
            &chars("Next", 0, 4),
            (72, 120),
            LineTextEnd::Paragraph,
        ),
        line(
            (BODY, 2),
            &chars("Right", 0, 5),
            (300, 100),
            LineTextEnd::Paragraph,
        ),
    ];
    texts.set_page(0, &lines);
    texts
}

const fn at(paragraph: usize, offset: u32) -> StoryOffset {
    StoryOffset { paragraph, offset }
}

const fn place(paragraph: usize, offset: u32, line_end: bool) -> TextPlace {
    TextPlace {
        story: BODY,
        at: at(paragraph, offset),
        line_end,
    }
}

const fn range(start: StoryOffset, end: StoryOffset) -> TextRange {
    TextRange {
        story: BODY,
        start,
        end,
    }
}

#[test]
fn hits_the_nearest_grapheme_boundary_of_the_line_that_holds_the_point() {
    let texts = columns();
    // "Hello world " from 72: the boundary after "He" is at 82.
    assert_eq!(texts.hit(0, (81.0, 105.0), None), Some(place(0, 2, false)));
    assert_eq!(texts.hit(0, (83.0, 105.0), None), Some(place(0, 2, false)));
    assert_eq!(texts.hit(0, (85.0, 105.0), None), Some(place(0, 3, false)));
    // Left of a line, its start; right of a wrapped line, its end, which belongs to it.
    assert_eq!(texts.hit(0, (10.0, 105.0), None), Some(place(0, 0, false)));
    assert_eq!(texts.hit(0, (200.0, 105.0), None), Some(place(0, 12, true)));
    // The next line starts at the same offset, which belongs to it.
    assert_eq!(texts.hit(0, (10.0, 115.0), None), Some(place(0, 12, false)));
    // Right of the end of a paragraph, its end.
    assert_eq!(texts.hit(0, (150.0, 125.0), None), Some(place(1, 4, false)));
}

/// A line of the empty paragraph `paragraph` of the body in the cell at `row` and `column` of
/// table 1, its box from `top`, in the cell's column `across`.
fn cell_line(
    paragraph: usize,
    (row, column): (usize, usize),
    across: (i64, i64),
    top: i64,
) -> TextLine {
    TextLine {
        column: (pt(across.0), pt(across.1)),
        cell: Some(CellPlace {
            table: 1,
            row,
            column,
        }),
        ..line(
            (BODY, paragraph),
            &[],
            (across.0, top),
            LineTextEnd::Paragraph,
        )
    }
}

#[test]
fn goes_to_the_table_cell_that_holds_the_point() {
    let mut texts = Texts::new(1);
    let empty = || paragraph("");
    texts.set_story(
        BODY,
        vec![
            paragraph("Date"),
            paragraph("abc"),
            empty(),
            empty(),
            empty(),
            empty(),
            empty(),
            empty(),
        ],
    );
    // "Date" at the right of the body column above a table of three columns: cell A of row 1
    // holds three lines, cells B and C one each; cell A of row 2 merges down from row 1's, and
    // its cells B and C hold one line each from 134 points.
    let mut lines = vec![
        TextLine {
            column: (pt(72), pt(300)),
            ..line(
                (BODY, 0),
                &chars("Date", 0, 4),
                (280, 60),
                LineTextEnd::Paragraph,
            )
        },
        TextLine {
            column: (pt(72), pt(140)),
            cell: Some(CellPlace {
                table: 1,
                row: 1,
                column: 1,
            }),
            ..line(
                (BODY, 1),
                &chars("abc", 0, 3),
                (72, 100),
                LineTextEnd::Paragraph,
            )
        },
    ];
    lines.extend([
        cell_line(2, (1, 1), (72, 140), 110),
        cell_line(3, (1, 1), (72, 140), 120),
        cell_line(4, (1, 2), (150, 220), 100),
        cell_line(5, (1, 3), (230, 300), 100),
        cell_line(6, (2, 2), (150, 220), 134),
        cell_line(7, (2, 3), (230, 300), 134),
    ]);
    texts.set_page(0, &lines);
    let paragraph_at = |point| texts.hit(0, point, None).unwrap().at.paragraph;
    // Right in cell B, nearer to cell C's line than to B's own, but in B's column.
    assert_eq!(paragraph_at((215.0, 105.0)), 4);
    // In cell C below its line, under the date's text: cell C, and not the date.
    assert_eq!(paragraph_at((290.0, 112.0)), 5);
    // In cell B as low as cell A's last line and nearer to row 2: cell B of row 1.
    assert_eq!(paragraph_at((200.0, 128.0)), 4);
    // Cell A in row 2, which it takes from row 1: its last line.
    assert_eq!(paragraph_at((100.0, 138.0)), 3);
    // Below the table under the date: the last row's cell C.
    assert_eq!(paragraph_at((290.0, 160.0)), 7);
    // Right of the table at row 2: its nearest cell.
    assert_eq!(paragraph_at((400.0, 138.0)), 7);
}

#[test]
fn goes_to_the_nearest_line_at_the_height_or_else_in_the_column() {
    let texts = columns();
    // Between the columns, at the height of the first line: the right column is nearer.
    assert_eq!(texts.hit(0, (290.0, 105.0), None), Some(place(2, 0, false)));
    assert_eq!(texts.hit(0, (140.0, 105.0), None), Some(place(0, 12, true)));
    // Below the left column, its last line, and not the right column's line.
    assert_eq!(texts.hit(0, (80.0, 400.0), None), Some(place(1, 2, false)));
    // Above everything, the header, unless the hit stays in the body.
    let head = texts.hit(0, (80.0, 0.0), None).unwrap();
    assert_eq!(head.story, TextStory::Header { page: 0 });
    assert_eq!(
        texts.hit(0, (80.0, 0.0), Some(BODY)),
        Some(place(0, 2, false))
    );
    assert_eq!(Texts::new(1).hit(0, (0.0, 0.0), None), None);
}

#[test]
fn stops_a_drag_at_the_edge_of_its_story_on_a_page_without_it() {
    let mut texts = columns();
    texts.pages.push(None);
    let header = TextStory::Header { page: 0 };
    let more = line(
        (BODY, 3),
        &chars("More", 0, 4),
        (72, 100),
        LineTextEnd::Paragraph,
    );
    texts.set_page(1, &[more]);
    let end_of_head = TextPlace {
        story: header,
        at: at(0, 4),
        line_end: false,
    };
    assert_eq!(
        texts.hit_in_story(1, (80.0, 105.0), header),
        Some(end_of_head)
    );
    assert_eq!(
        texts.hit_in_story(1, (80.0, 105.0), BODY),
        Some(place(3, 2, false))
    );
}

#[test]
fn divides_a_ligature_evenly_between_its_characters() {
    let mut texts = Texts::new(1);
    texts.set_story(BODY, vec![paragraph("office")]);
    let spans = [(0, 1, 5), (1, 4, 12), (4, 5, 5), (5, 6, 5)];
    texts.set_page(
        0,
        &[line((BODY, 0), &spans, (0, 0), LineTextEnd::Paragraph)],
    );
    // "ffi" spans 5 to 17, 4 points for each of its letters.
    assert_eq!(texts.hit(0, (9.5, 5.0), None), Some(place(0, 2, false)));
    assert_eq!(texts.hit(0, (12.5, 5.0), None), Some(place(0, 3, false)));
    let boxes = texts.boxes(range(at(0, 2), at(0, 3)), |_| true);
    let expected = PageBox {
        page: 0,
        left: 9.0,
        top: 0.0,
        width: 4.0,
        height: 10.0,
    };
    assert_eq!(boxes, [expected]);
}

/// A line of "abc אבג": the Hebrew word drawn right to left after the Latin one.
fn mixed() -> Texts {
    let text = "abc \u{5D0}\u{5D1}\u{5D2}";
    let mut texts = Texts::new(1);
    texts.set_story(BODY, vec![paragraph(text)]);
    let mut spans = chars(text, 0, 4);
    spans.extend(chars(text, 4, 10).into_iter().rev());
    texts.set_page(
        0,
        &[line((BODY, 0), &spans, (0, 0), LineTextEnd::Paragraph)],
    );
    texts
}

#[test]
fn hits_right_to_left_clusters_from_their_right_edge() {
    let texts = mixed();
    // The Hebrew letters stand at 20 (gimel, bytes 8 to 10), 25 (bet) and 30 (alef).
    assert_eq!(texts.hit(0, (24.0, 5.0), None), Some(place(0, 8, false)));
    assert_eq!(texts.hit(0, (21.0, 5.0), None), Some(place(0, 10, false)));
    assert_eq!(texts.hit(0, (34.0, 5.0), None), Some(place(0, 4, false)));
}

#[test]
fn gives_a_mixed_line_a_box_for_each_visual_stretch_of_a_range() {
    let texts = mixed();
    // "c " and alef: one stretch from 10 to 20, and alef alone from 30 to 35.
    let boxes = texts.boxes(range(at(0, 2), at(0, 6)), |_| true);
    let edges: Vec<(f64, f64)> = boxes.iter().map(|b| (b.left, b.left + b.width)).collect();
    assert_eq!(edges, [(10.0, 20.0), (30.0, 35.0)]);
}

#[test]
fn gives_a_box_for_each_line_that_a_range_meets_on_the_kept_pages() {
    let texts = columns();
    let selected = range(at(0, 6), at(1, 2));
    let boxes = texts.boxes(selected, |_| true);
    let edges: Vec<(f64, f64, f64)> = boxes
        .iter()
        .map(|b| (b.left, b.top, b.left + b.width))
        .collect();
    // "world " to the end of the first line, the whole second line, and "Ne".
    assert_eq!(
        edges,
        [
            (102.0, 100.0, 132.0),
            (72.0, 110.0, 97.0),
            (72.0, 120.0, 82.0)
        ]
    );
    assert_eq!(texts.boxes(selected, |page| page != 0), []);
    assert_eq!(texts.boxes(range(at(0, 6), at(0, 6)), |_| true), []);
}

#[test]
fn copies_paragraphs_with_line_breaks_and_the_cells_of_a_row_with_tabs() {
    let texts = columns();
    assert_eq!(texts.text(range(at(0, 6), at(1, 2))), "world again\nNe");
    let in_cell = |text: &str, row, column| {
        let mut own = paragraph(text);
        own.cell = Some(CellPlace {
            table: 0,
            row,
            column,
        });
        own
    };
    let mut table = Texts::new(0);
    let paragraphs = vec![
        in_cell("a", 0, 1),
        in_cell("b", 0, 2),
        in_cell("b2", 0, 2),
        in_cell("c", 1, 1),
        in_cell("d", 1, 2),
        paragraph("after"),
    ];
    table.set_story(BODY, paragraphs);
    assert_eq!(table.text(table.story_range(BODY)), "a\tb\nb2\nc\td\nafter");
}

#[test]
fn finds_with_full_case_folding_across_lines_but_not_across_paragraphs() {
    let mut texts = columns();
    let paragraphs = vec![paragraph("Die Stra\u{df}e, world again"), paragraph("Next")];
    texts.set_story(BODY, paragraphs);
    let found: Vec<TextRange> = texts.find("STRASSE").iter().map(|f| f.range).collect();
    assert_eq!(found, [range(at(0, 4), at(0, 11))]);
    assert_eq!(texts.find("world again").len(), 1);
    assert_eq!(texts.find("againnext"), []);
    assert_eq!(texts.find(""), []);
}

#[test]
fn orders_the_matches_by_the_reading_order_of_the_pages() {
    let mut texts = columns();
    texts.set_story(TextStory::Header { page: 0 }, vec![paragraph("Hello head")]);
    let found = texts.find("hello");
    let stories: Vec<TextStory> = found.iter().map(|f| f.range.story).collect();
    // The body was given first, but the header comes first on the page.
    assert_eq!(stories, [TextStory::Header { page: 0 }, BODY]);
    assert!(found.iter().all(|f| f.page == Some(0)));
}

#[test]
fn selects_a_word_with_the_spaces_after_it_and_a_paragraph_with_its_end() {
    let texts = columns();
    let unit = |offset, unit| texts.unit_range(place(0, offset, false), unit);
    assert_eq!(unit(7, Unit::Word), (at(0, 6), at(0, 12)));
    assert_eq!(unit(5, Unit::Word), (at(0, 5), at(0, 6)));
    assert_eq!(unit(17, Unit::Word), (at(0, 12), at(0, 17)));
    assert_eq!(unit(7, Unit::Paragraph), (at(0, 0), at(1, 0)));
    assert_eq!(unit(7, Unit::Grapheme), (at(0, 7), at(0, 7)));
    let last = texts.unit_range(place(2, 1, false), Unit::Paragraph);
    assert_eq!(last, (at(2, 0), at(2, 5)));
}

#[test]
fn selects_a_sentence_with_the_spaces_after_it_and_the_last_with_the_paragraph_end() {
    let mut texts = Texts::new(1);
    texts.set_story(
        BODY,
        vec![
            paragraph("First one. Second one.  Third"),
            paragraph("Next"),
        ],
    );
    let sentence =
        |paragraph, offset| texts.unit_range(place(paragraph, offset, false), Unit::Sentence);
    assert_eq!(sentence(0, 3), (at(0, 0), at(0, 11)));
    assert_eq!(sentence(0, 11), (at(0, 11), at(0, 24)));
    assert_eq!(sentence(0, 23), (at(0, 11), at(0, 24)));
    assert_eq!(sentence(0, 26), (at(0, 24), at(1, 0)));
    assert_eq!(sentence(0, 29), (at(0, 24), at(1, 0)));
    assert_eq!(sentence(1, 2), (at(1, 0), at(1, 4)));
}

#[test]
fn selects_by_the_unit_of_the_number_of_clicks_and_the_command_key() {
    let units: Vec<Unit> = (1..=4)
        .map(|clicks| Unit::of_press(clicks, false))
        .collect();
    assert_eq!(
        units,
        [Unit::Grapheme, Unit::Word, Unit::Paragraph, Unit::Paragraph]
    );
    let units: Vec<Unit> = (1..=3).map(|clicks| Unit::of_press(clicks, true)).collect();
    assert_eq!(units, [Unit::Sentence, Unit::Word, Unit::Paragraph]);
}

#[test]
fn finds_the_words_of_thai_text_once_it_has_the_dictionaries() {
    let thai = "\u{e17}\u{e38}\u{e01}\u{e2a}\u{e2d}\u{e07}\u{e2a}\u{e31}\u{e1b}\u{e14}\u{e32}\u{e2b}\u{e4c}";
    let mut texts = Texts::new(0);
    texts.set_story(BODY, vec![paragraph("Latin only")]);
    assert!(!texts.needs_dictionaries());
    texts.set_story(TextStory::Footnotes, vec![paragraph(thai)]);
    assert!(texts.needs_dictionaries());
    let place = TextPlace {
        story: TextStory::Footnotes,
        ..place(0, 12, false)
    };
    let word = texts.unit_range(place, Unit::Word);
    assert_eq!(word, (at(0, 0), at(0, 39)));
    texts.set_words(Words::compiled());
    assert!(!texts.needs_dictionaries());
    // Three words: bytes 0 to 9, 9 to 18 and 18 to 39.
    let word = texts.unit_range(place, Unit::Word);
    assert_eq!(word, (at(0, 9), at(0, 18)));
}

#[test]
fn refuses_a_blob_that_holds_no_icu4x_data() {
    let error = Words::with_dictionaries(b"no data".to_vec()).unwrap_err();
    assert!(
        error
            .to_string()
            .starts_with("the word dictionaries cannot be read")
    );
}

#[test]
fn keeps_a_drag_in_a_text_box_inside_its_text_box() {
    let mut texts = columns();
    let boxes = TextStory::TextBox { page: 0, number: 0 };
    texts.set_story(boxes, vec![paragraph("Boxed")]);
    let lines = [
        line(
            (boxes, 0),
            &chars("Boxed", 0, 5),
            (200, 200),
            LineTextEnd::Paragraph,
        ),
        line(
            (BODY, 0),
            &chars(WRAPPED, 0, 12),
            (72, 100),
            LineTextEnd::Wrap,
        ),
    ];
    texts.set_page(0, &lines);
    // Over the body, the drag's focus stays in the text box: at the end of its line, the
    // nearest line of the story.
    let focus = texts.hit_in_story(0, (300.0, 105.0), boxes).unwrap();
    assert_eq!((focus.story, focus.at), (boxes, at(0, 5)));
    let selected = TextRange::between(
        TextPlace {
            story: boxes,
            at: at(0, 0),
            line_end: false,
        },
        focus,
    );
    assert_eq!(texts.text(selected.unwrap()), "Boxed");
}

#[test]
fn copies_a_word_that_an_automatic_hyphen_breaks_without_the_hyphen() {
    let word = "Characterization";
    let mut texts = Texts::new(1);
    texts.set_story(BODY, vec![paragraph(word)]);
    let mut first = line((BODY, 0), &chars(word, 0, 6), (72, 100), LineTextEnd::Wrap);
    first.hyphen = Some(EndHyphen::Automatic);
    let second = line(
        (BODY, 0),
        &chars(word, 6, 16),
        (72, 110),
        LineTextEnd::Paragraph,
    );
    texts.set_page(0, &[first, second]);
    let start = texts.hit(0, (60.0, 105.0), None).unwrap();
    let end = texts.hit(0, (300.0, 115.0), None).unwrap();
    let selected = TextRange::between(start, end).unwrap();
    assert_eq!(texts.text(selected), word);
    assert_eq!(texts.boxes(selected, |_| true).len(), 2);
}

#[test]
fn reads_the_paragraphs_of_a_page_in_reading_order_with_the_levels_of_the_headings() {
    let texts = columns();
    let level = |paragraph: &StoryParagraph| (paragraph.text == "Next").then_some(1);
    let read = |story, paragraph, text: &str, outline_level| ReadingParagraph {
        story,
        paragraph,
        text: text.to_owned(),
        outline_level,
    };
    assert_eq!(
        texts.reading(0, level),
        [
            read(TextStory::Header { page: 0 }, 0, "Head", None),
            read(BODY, 0, WRAPPED, None),
            read(BODY, 1, "Next", Some(1)),
            read(BODY, 2, "Right", None),
        ]
    );
    assert_eq!(texts.reading(1, level), []);
}

#[test]
fn reads_the_part_of_a_paragraph_on_each_page_without_its_objects() {
    let text = "Up \u{FFFC}here\nand over";
    let mut texts = Texts::new(2);
    texts.set_story(BODY, vec![paragraph(text), paragraph(" ")]);
    let first = line(
        (BODY, 0),
        &chars(text, 0, 11),
        (72, 100),
        LineTextEnd::LineBreak,
    );
    let second = line(
        (BODY, 0),
        &chars(text, 11, 15),
        (72, 110),
        LineTextEnd::Wrap,
    );
    let third = line(
        (BODY, 0),
        &chars(text, 15, 19),
        (72, 100),
        LineTextEnd::Paragraph,
    );
    let blank = line(
        (BODY, 1),
        &chars(" ", 0, 1),
        (72, 110),
        LineTextEnd::Paragraph,
    );
    texts.set_page(0, &[first, second]);
    texts.set_page(1, &[third, blank]);
    let read = |page| -> Vec<String> {
        texts
            .reading(page, |_| None)
            .into_iter()
            .map(|paragraph| paragraph.text)
            .collect()
    };
    assert_eq!(read(0), ["Up here\nand"]);
    assert_eq!(read(1), ["over"]);
}

#[test]
fn puts_the_caret_at_a_places_edge_and_at_a_wrap_on_the_side_that_it_asks_for() {
    let texts = columns();
    let caret = |offset, at_end| {
        texts
            .caret(BODY, at(0, offset), at_end, |_| true)
            .map(|found| (found.left, found.top, found.width, found.height))
    };
    assert_eq!(caret(3, false), Some((87.0, 100.0, 0.0, 10.0)));
    // At the wrap after "world ", the end of the first line or the start of the second.
    assert_eq!(caret(12, true), Some((132.0, 100.0, 0.0, 10.0)));
    assert_eq!(caret(12, false), Some((72.0, 110.0, 0.0, 10.0)));
    assert_eq!(texts.caret(BODY, at(0, 3), false, |_| false), None);
    // In a mixed line, the end of the space and the start of the Hebrew word lie apart.
    let mixed = mixed();
    let edge = |at_end| {
        mixed
            .caret(BODY, at(0, 4), at_end, |_| true)
            .map(|found| found.left)
    };
    assert_eq!(edge(true), Some(20.0));
    assert_eq!(edge(false), Some(35.0));
}

#[test]
fn boxes_an_empty_line_that_a_selection_crosses_at_its_left_edge() {
    let mut texts = Texts::new(1);
    let story = vec![paragraph("One"), paragraph(""), paragraph("Two")];
    texts.set_story(BODY, story);
    let lines = [
        line(
            (BODY, 0),
            &chars("One", 0, 3),
            (72, 100),
            LineTextEnd::Paragraph,
        ),
        line((BODY, 1), &[], (90, 110), LineTextEnd::Paragraph),
        line(
            (BODY, 2),
            &chars("Two", 0, 3),
            (72, 120),
            LineTextEnd::Paragraph,
        ),
    ];
    texts.set_page(0, &lines);
    let boxes = texts.boxes(range(at(0, 0), at(2, 3)), |_| true);
    let empty: Vec<(f64, f64)> = boxes
        .iter()
        .filter(|found| (105.0..115.0).contains(&found.top))
        .map(|found| (found.left, found.width))
        .collect();
    assert_eq!(empty, [(90.0, 2.5)], "{boxes:?}");
    let caret = texts.caret(BODY, at(1, 0), false, |_| true).unwrap();
    assert_eq!(caret.left, 90.0);
    assert_eq!(texts.hit(0, (200.0, 115.0), None).unwrap().at, at(1, 0));
}

#[test]
fn hits_and_boxes_a_turned_line_as_its_frame_lies_on_the_page() {
    let mut texts = Texts::new(1);
    texts.set_story(BODY, vec![paragraph("Up")]);
    // "Up" from (100, 200) in a frame that turns to read up the page, its start at (300, 500):
    // a step along the line goes up the page, and a step down it goes right.
    let turned = TextLine {
        turn: Some(LineTurn {
            from: (pt(100), pt(200)),
            to: (pt(300), pt(500)),
            turn: Turn {
                xx: 0,
                yx: -Turn::SCALE,
                xy: Turn::SCALE,
                yy: 0,
            },
        }),
        ..line(
            (BODY, 0),
            &chars("Up", 0, 2),
            (100, 200),
            LineTextEnd::Paragraph,
        )
    };
    texts.set_page(0, &[turned]);
    let boxes = texts.boxes(range(at(0, 0), at(0, 1)), |_| true);
    let edges: Vec<(f64, f64, f64, f64)> = boxes
        .iter()
        .map(|found| (found.left, found.top, found.width, found.height))
        .collect();
    assert_eq!(edges, [(300.0, 495.0, 10.0, 5.0)]);
    assert_eq!(texts.hit(0, (305.0, 497.0), None).unwrap().at, at(0, 1));
    assert_eq!(texts.hit(0, (305.0, 492.0), None).unwrap().at, at(0, 2));
    assert!(texts.over_line(0, (305.0, 492.0)));
    assert!(!texts.over_line(0, (330.0, 492.0)));
    let caret = texts.caret(BODY, at(0, 1), false, |_| true).unwrap();
    assert_eq!(
        (caret.left, caret.top, caret.width, caret.height),
        (300.0, 495.0, 10.0, 0.0)
    );
}

#[test]
fn hits_embedded_ltr_run_boundaries_inside_rtl_paragraph_left_to_right() {
    // RTL paragraph "مرحبا World 2026 عالم" laid out visually left-to-right as:
    //   [عالم reversed] [' ' 28..29] ["World 2026" LTR] [' ' 10..11] [مرحبا reversed]
    let text = "مرحبا World 2026 عالم";
    let rtl_start = text.find("عالم").unwrap();
    let ltr_start = text.find("World").unwrap();
    let ltr_end = ltr_start + "World 2026".len();
    let mut visual = Vec::new();
    // "عالم" in visual order (reversed)
    let mut tail = chars(text, rtl_start, text.len());
    tail.reverse();
    visual.extend(tail);
    // Space before "عالم"
    visual.extend(chars(text, ltr_end, rtl_start));
    // Embedded LTR "World 2026" in visual LTR order
    let ltr_visual_idx = visual.len();
    visual.extend(chars(text, ltr_start, ltr_end));
    let ltr_last_visual_idx = visual.len() - 1;
    // Space after "مرحبا"
    visual.extend(chars(text, ltr_start - 1, ltr_start));
    // "مرحبا" in visual order (reversed)
    let mut head = chars(text, 0, ltr_start - 1);
    head.reverse();
    visual.extend(head);

    let mut texts = Texts::new(1);
    texts.set_story(BODY, vec![paragraph(text)]);
    texts.set_page(
        0,
        &[line((BODY, 0), &visual, (72, 100), LineTextEnd::Paragraph)],
    );

    // First cluster of embedded LTR ('W') at x = 72 + 5 * ltr_visual_idx:
    // clicking its left side must land BEFORE 'W' (ltr_start), right side AFTER 'W' (ltr_start+1).
    let w_left = 72.0 + 5.0 * f64::from(u32::try_from(ltr_visual_idx).unwrap());
    assert_eq!(
        texts.hit(0, (w_left + 1.0, 105.0), None).unwrap().at.offset,
        u32::try_from(ltr_start).unwrap()
    );
    assert_eq!(
        texts.hit(0, (w_left + 4.0, 105.0), None).unwrap().at.offset,
        u32::try_from(ltr_start + 1).unwrap()
    );

    // Last cluster of embedded LTR ('6') at x = 72 + 5 * ltr_last_visual_idx:
    // clicking its left side must land BEFORE '6' (ltr_end-1), right side AFTER '6' (ltr_end).
    let six_left = 72.0 + 5.0 * f64::from(u32::try_from(ltr_last_visual_idx).unwrap());
    assert_eq!(
        texts
            .hit(0, (six_left + 1.0, 105.0), None)
            .unwrap()
            .at
            .offset,
        u32::try_from(ltr_end - 1).unwrap()
    );
    assert_eq!(
        texts
            .hit(0, (six_left + 4.0, 105.0), None)
            .unwrap()
            .at
            .offset,
        u32::try_from(ltr_end).unwrap()
    );

    // Selecting from 'W' to after '6' copies exact logical "World 2026".
    let from = texts.hit(0, (w_left + 1.0, 105.0), None).unwrap();
    let to = texts.hit(0, (six_left + 4.0, 105.0), None).unwrap();
    assert_eq!(
        texts.text(TextRange::between(from, to).unwrap()),
        "World 2026"
    );

    // Selecting across the entire paragraph returns exact logical Unicode text.
    let total_end = u32::try_from(text.len()).unwrap();
    assert_eq!(texts.text(range(at(0, 0), at(0, total_end))), text);
}

fn addressed_paragraph(text: &str, address: f_office::Address) -> StoryParagraph {
    let mut own = paragraph(text);
    own.head.address = Some(address);
    own
}

fn top_para_address(n: usize) -> f_office::Address {
    f_office::Address::top(f_office::AddressStep::Paragraph(
        std::num::NonZeroUsize::new(n).unwrap(),
    ))
}

fn table_cell_address() -> f_office::Address {
    use std::num::NonZeroUsize;

    use f_office::{Address, AddressStep};

    let one = NonZeroUsize::new(1).unwrap();
    Address::top(AddressStep::Table(one))
        .then(AddressStep::Row(one))
        .then(AddressStep::Cell(one))
        .then(AddressStep::Paragraph(one))
}

#[test]
fn splice_story_tracks_dictionaries_incrementally() {
    let mut texts = Texts::new(2);
    texts.set_story(
        BODY,
        vec![
            addressed_paragraph("Heading", top_para_address(1)),
            addressed_paragraph("Alpha Beta", top_para_address(2)),
        ],
    );
    assert!(!texts.needs_dictionaries());

    assert!(texts.splice_story(
        BODY,
        1..2,
        vec![addressed_paragraph("Alpha 日本語", top_para_address(2))],
        &[],
    ));
    assert!(texts.needs_dictionaries());

    assert!(texts.splice_story(
        BODY,
        1..2,
        vec![addressed_paragraph("Alpha edited", top_para_address(2))],
        &[],
    ));
    assert!(!texts.needs_dictionaries());

    let header = TextStory::Header { page: 0 };
    texts.set_story(header, vec![paragraph("ภาษาไทย")]);
    assert!(texts.needs_dictionaries());
    texts.sync_pages(2, &[0, 1]);
    assert!(!texts.needs_dictionaries());
}

fn assert_texts_body_parity(inc: &Texts, expected: Vec<StoryParagraph>) {
    let mut cold = Texts::new(2);
    cold.set_story(BODY, expected);
    assert_eq!(inc.paragraphs(BODY), cold.paragraphs(BODY));
    assert_eq!(
        inc.text(inc.story_range(BODY)),
        cold.text(cold.story_range(BODY))
    );
    assert_eq!(inc.find("link"), cold.find("link"));
}

#[test]
fn splice_story_shifts_top_level_addresses_and_matches_full_set() {
    let cell_addr = table_cell_address();
    let mut inc = Texts::new(2);
    inc.set_story(
        BODY,
        vec![
            addressed_paragraph("Heading", top_para_address(1)),
            addressed_paragraph("Alpha Beta", top_para_address(2)),
            addressed_paragraph("Cell text", cell_addr.clone()),
            addressed_paragraph("Link tail", top_para_address(4)),
        ],
    );

    assert!(inc.splice_story(
        BODY,
        1..2,
        vec![
            addressed_paragraph("Alpha", top_para_address(2)),
            addressed_paragraph("edited", top_para_address(3)),
        ],
        &[],
    ));
    assert_eq!(
        (
            inc.story_len(BODY),
            inc.paragraphs(BODY)[3].head.address.as_ref(),
            inc.paragraphs(BODY)[4].head.address.as_ref(),
        ),
        (5, Some(&cell_addr), Some(&top_para_address(5)))
    );

    assert!(inc.splice_story(
        BODY,
        1..3,
        vec![addressed_paragraph("Alpha edited", top_para_address(2))],
        &[],
    ));
    assert_texts_body_parity(
        &inc,
        vec![
            addressed_paragraph("Heading", top_para_address(1)),
            addressed_paragraph("Alpha edited", top_para_address(2)),
            addressed_paragraph("Cell text", cell_addr),
            addressed_paragraph("Link tail", top_para_address(4)),
        ],
    );
}

/// The address of the paragraph `paragraph` of the cell `cell` of the row `row` of the body's
/// table `table`, each counted from 1.
fn cell_paragraph_address(
    table: usize,
    row: usize,
    cell: usize,
    paragraph: usize,
) -> f_office::Address {
    use f_office::{Address, AddressStep};

    let number = |n| std::num::NonZeroUsize::new(n).unwrap();
    Address::top(AddressStep::Table(number(table)))
        .then(AddressStep::Row(number(row)))
        .then(AddressStep::Cell(number(cell)))
        .then(AddressStep::Paragraph(number(paragraph)))
}

/// A splice of paragraphs of a cell that adds or removes paragraphs shifts the paragraph steps
/// of the later paragraphs of that cell alone: those of the next cell and the body's paragraphs
/// after the table keep their addresses.
#[test]
fn splice_story_of_a_cell_shifts_only_the_later_paragraphs_of_the_cell() {
    let story = |cell_paragraphs: &[(&str, usize)]| {
        let mut paragraphs = vec![addressed_paragraph("Heading", top_para_address(1))];
        paragraphs.extend(
            cell_paragraphs
                .iter()
                .map(|&(text, n)| addressed_paragraph(text, cell_paragraph_address(1, 1, 1, n))),
        );
        paragraphs.push(addressed_paragraph(
            "Next cell",
            cell_paragraph_address(1, 1, 2, 1),
        ));
        paragraphs.push(addressed_paragraph("Tail", top_para_address(2)));
        paragraphs
    };
    let mut inc = Texts::new(2);
    inc.set_story(BODY, story(&[("Alpha Beta", 1), ("Gamma", 2)]));
    let first = cell_paragraph_address(1, 1, 1, 1);
    let (_, cell) = first.steps().split_last().unwrap();

    // A split of the cell's first paragraph.
    assert!(inc.splice_story(
        BODY,
        1..2,
        vec![
            addressed_paragraph("Alpha", cell_paragraph_address(1, 1, 1, 1)),
            addressed_paragraph("Beta", cell_paragraph_address(1, 1, 1, 2)),
        ],
        cell,
    ));
    assert_texts_body_parity(&inc, story(&[("Alpha", 1), ("Beta", 2), ("Gamma", 3)]));

    // A merge of its two first paragraphs again.
    assert!(inc.splice_story(
        BODY,
        1..3,
        vec![addressed_paragraph(
            "Alpha Beta",
            cell_paragraph_address(1, 1, 1, 1)
        )],
        cell,
    ));
    assert_texts_body_parity(&inc, story(&[("Alpha Beta", 1), ("Gamma", 2)]));
}

/// A splice that takes paragraphs of other containers with it, here a cell before the body's
/// paragraph that it splits, shifts the later paragraphs of the container that it names: the
/// body's later paragraphs take new numbers, and the cell of the next table keeps its address.
#[test]
fn splice_story_shifts_the_paragraphs_of_the_container_that_it_names() {
    let story = |parts: &[&str]| {
        let mut paragraphs = vec![
            addressed_paragraph("Heading", top_para_address(1)),
            addressed_paragraph("First cell", cell_paragraph_address(1, 1, 1, 1)),
        ];
        paragraphs.extend(
            parts
                .iter()
                .enumerate()
                .map(|(index, &text)| addressed_paragraph(text, top_para_address(index + 2))),
        );
        paragraphs.push(addressed_paragraph(
            "Second cell",
            cell_paragraph_address(2, 1, 1, 1),
        ));
        paragraphs.push(addressed_paragraph(
            "Tail",
            top_para_address(parts.len() + 2),
        ));
        paragraphs
    };
    let mut inc = Texts::new(2);
    inc.set_story(BODY, story(&["Alpha Beta"]));
    let mut split = story(&["Alpha", "Beta"]);
    let replacement: Vec<StoryParagraph> = split.drain(1..4).collect();
    assert!(inc.splice_story(BODY, 1..3, replacement, &[]));
    assert_texts_body_parity(&inc, story(&["Alpha", "Beta"]));
}

/// A splice of the body's story that adds or removes paragraphs moves the paragraphs of the lines
/// of the given pages after it, so that a page that the splice did not change reads the same
/// paragraphs after it.
#[test]
fn splice_story_moves_the_paragraphs_of_the_given_pages_after_it() {
    let mut texts = Texts::new(2);
    texts.set_story(
        BODY,
        vec![paragraph("Alpha"), paragraph("Beta"), paragraph("Gamma")],
    );
    let one = |index, text: &str, top| {
        line(
            (BODY, index),
            &chars(text, 0, text.len()),
            (72, top),
            LineTextEnd::Paragraph,
        )
    };
    texts.set_page(0, &[one(0, "Alpha", 72), one(1, "Beta", 82)]);
    texts.set_page(1, &[one(2, "Gamma", 72)]);
    let read = |texts: &Texts, page| -> Vec<(usize, String)> {
        texts
            .reading(page, |_| None)
            .into_iter()
            .map(|read| (read.paragraph, read.text))
            .collect()
    };
    texts.sync_pages(2, &[0]);
    assert!(texts.splice_story(BODY, 1..2, vec![paragraph("Be"), paragraph("ta")], &[]));
    assert_eq!(read(&texts, 1), [(3, "Gamma".to_owned())]);
    texts.sync_pages(2, &[0]);
    assert!(texts.splice_story(BODY, 1..3, vec![paragraph("Beta")], &[]));
    assert_eq!(read(&texts, 1), [(2, "Gamma".to_owned())]);
}

/// Forgetting the pages' text maps forgets every page's map and the per-page stories, and keeps
/// the running stories' text.
#[test]
fn forget_pages_forgets_every_page_map_and_keeps_the_running_stories() {
    let mut texts = Texts::new(2);
    texts.set_story(BODY, vec![paragraph("Alpha"), paragraph("Beta")]);
    let header = TextStory::Header { page: 0 };
    texts.set_story(header, vec![paragraph("Head")]);
    let one = |index, text: &str| {
        line(
            (BODY, index),
            &chars(text, 0, text.len()),
            (72, 72),
            LineTextEnd::Paragraph,
        )
    };
    texts.set_page(0, &[one(0, "Alpha")]);
    texts.set_page(1, &[one(1, "Beta")]);
    texts.forget_pages();
    assert!(!texts.has_page(0) && !texts.has_page(1));
    assert_eq!(texts.story_len(BODY), 2);
    assert_eq!(texts.story_len(header), 0);
}
