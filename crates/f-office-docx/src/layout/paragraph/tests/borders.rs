//! The borders of paragraphs outside tables: boxed paragraphs, the reach of the lines, at-least
//! lines and double lines; and the fills at the lines, in every story and in table cells too.

use std::fmt::Write as _;

use f_office_paint::{DisplayList, Item};

use crate::layout::testing::{
    AnchoredShape, NORMAL, SINGLE, ShapeText, at, base, du, find, lay_out, on_base_with, p,
    pass_with, rects,
};
use crate::numbering::Numbering;
use crate::quirks::{
    BetweenBorders, BorderWidthUnit, BottomBorderParts, FillAtLines, NoneBorders,
    SectionEndBorders, SpaceAfterFill,
};

#[test]
fn draws_the_side_lines_of_a_boxed_paragraph() {
    let side = r#"w:val="single" w:sz="4""#;
    let list = lay_out(
        &format!(
            r#"<w:p><w:pPr><w:pBdr><w:top {side} w:space="1"/><w:left {side} w:space="4"/><w:bottom {side} w:space="1"/><w:right {side} w:space="4"/></w:pBdr></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#
        ),
        NORMAL,
        None,
    );
    let mut rects = rects(&list, 0);
    rects.sort_unstable();
    // The text runs from 300 to 2250 device dots. The side lines lie the 6 units of the
    // reach and the 4 pt space, rounded down to 16 units, outside it, and the top and bottom
    // lines run between them. The 0.5 pt lines are 2 units wide.
    let (top, bottom) = (rects[1], rects[2]);
    assert_eq!((top.0, top.2, top.1), (278, 2272 - 278, 300));
    assert_eq!((bottom.0, bottom.2), (278, 2272 - 278));
    let (left, right) = (rects[0], rects[3]);
    assert_eq!((left.0, left.2, right.0, right.2), (276, 2, 2272, 2));
    // The side lines run from the top line's top to the bottom line's bottom.
    assert_eq!((left.1, left.1 + left.3), (top.1, bottom.1 + bottom.3));
    assert_eq!((right.1, right.3), (left.1, left.3));
}

#[test]
fn extends_paragraph_borders_by_the_same_physical_reach_on_each_device() {
    let body = r#"<w:p><w:pPr><w:ind w:left="7" w:right="13"/><w:pBdr><w:top w:val="single" w:sz="4"/></w:pBdr></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#;
    for (dpi, left, right) in [(300, 295, 2253), (288, 283, 2163), (600, 591, 4507)] {
        let device = crate::grid::Device::per_inch(dpi).unwrap();
        let target = (device, crate::grid::base_quirks());
        let list = pass_with(body, (NORMAL, None), None, Numbering::default(), target).list;
        let line = list.pages()[0]
            .items()
            .iter()
            .find_map(|item| match item {
                Item::Rect(r) => Some(r),
                _ => None,
            })
            .unwrap();
        assert_eq!(line.x.units(), left * device.dots(1).units(), "{dpi}");
        assert_eq!(
            line.x.units() + line.width.units(),
            right * device.dots(1).units(),
            "{dpi}"
        );
    }
}

#[test]
fn puts_the_top_border_of_an_at_least_line_on_its_single_line() {
    let bordered = |spacing: &str| {
        lay_out(
            &format!(
                r#"<w:p><w:pPr><w:pBdr><w:top {SINGLE} w:space="1"/></w:pBdr>{spacing}</w:pPr><w:r><w:t>a</w:t></w:r></w:p>{}"#,
                p("b")
            ),
            NORMAL,
            None,
        )
    };
    let single = bordered("");
    let least = bordered(r#"<w:spacing w:line="320" w:lineRule="atLeast"/>"#);
    let top = |list: &DisplayList| rects(list, 0)[0].1;
    // The single line of the fake font at 10 pt starts under the 0.5 pt line and its 1 pt
    // space, at the 72 pt margin. A minimum of 16 pt puts the 6 pt above the single line, and
    // the border stands on the single line: as far above the baseline as above a single line.
    assert_eq!(top(&single), 300);
    let (a, b) = (at(&least, 'a').1, at(&single, 'a').1);
    assert_eq!(a - top(&least), b - top(&single));
    // The lines stay where the minimum puts them: the line is 6 pt (25 device dots) lower,
    // and the next paragraph comes 6 pt later.
    assert_eq!(a - b, 25);
    assert_eq!(at(&least, 'b').1 - at(&single, 'b').1, 25);
}

#[test]
fn draws_a_double_border_as_two_lines_with_a_gap_of_the_same_width() {
    // Lines of 1 pt (8 eighths), 20 twips each: the border takes 60 twips above the text.
    let bordered = r#"<w:p><w:pPr><w:pBdr><w:top w:val="double" w:sz="8"/></w:pBdr></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#;
    let list = lay_out(bordered, NORMAL, None);
    assert_eq!(find(&list, 'a').2, base(1440 + 60));
    let lines: Vec<(i64, i64)> = rects(&list, 0).iter().map(|r| (r.1, r.3)).collect();
    assert_eq!(lines, [(du(1440), du(20)), (du(1480), du(20))]);
}

#[test]
fn keeps_the_space_of_a_border_of_none_where_the_target_keeps_it() {
    let body = format!(
        r#"<w:p><w:pPr><w:pBdr><w:bottom w:val="none" w:sz="0" w:space="10"/></w:pBdr></w:pPr><w:r><w:t>a</w:t></w:r></w:p>{}<w:p><w:pPr><w:pBdr><w:bottom w:val="nil" w:space="10"/></w:pBdr></w:pPr><w:r><w:t>c</w:t></w:r></w:p>{}"#,
        p("b"),
        p("d")
    );
    let lay = |rule| {
        let target = crate::layout::testing::target_at(300, |p| p.with_variant(rule));
        let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
        let lines = ['a', 'b', 'c', 'd'].map(|c| at(&list, c).1);
        (lines, rects(&list, 0).len())
    };
    let (dropped, dropped_rects) = lay(NoneBorders::Dropped);
    let (kept, kept_rects) = lay(NoneBorders::KeepSpace);
    // With the rule, the 10 pt of the border of none, 41.67 dots, stand below the first
    // paragraph, and every later line lies that much lower; the border of nil takes nothing.
    // Neither draws a line.
    let shift = kept
        .iter()
        .zip(dropped)
        .map(|(k, d)| k - d)
        .collect::<Vec<_>>();
    assert_eq!(shift[0], 0);
    assert!(
        shift[1..].iter().all(|s| (41..=42).contains(s)),
        "{shift:?}"
    );
    assert_eq!((dropped_rects, kept_rects), (0, 0));
}

/// A rectangle of a page in device dots: x, y, width and height, as `rects` gives it.
type Rect = (i64, i64, i64, i64);

/// The baselines of the paragraphs `a` to `d` of three paragraphs with a between line of 3 pt and
/// a space of 6 pt and a plain one after them, and the rectangles of the first page in order,
/// laid out on a device of 300 dots an inch under `rule`.
fn between_group(rule: BetweenBorders) -> ([i64; 4], Vec<Rect>) {
    let between =
        r#"<w:pPr><w:pBdr><w:between w:val="single" w:sz="24" w:space="6"/></w:pBdr></w:pPr>"#;
    let body = ['a', 'b', 'c']
        .map(|c| format!("<w:p>{between}<w:r><w:t>{c}</w:t></w:r></w:p>"))
        .concat()
        + &p("d");
    let target = crate::layout::testing::target_at(300, |p| p.with_variant(rule));
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    let mut drawn = rects(&list, 0);
    drawn.sort_unstable();
    (['a', 'b', 'c', 'd'].map(|c| at(&list, c).1), drawn)
}

#[test]
fn adds_the_room_of_the_line_between_the_paragraphs_of_a_group_where_the_target_draws_it() {
    let (dropped, dropped_rects) = between_group(BetweenBorders::Dropped);
    let (drawn, _) = between_group(BetweenBorders::Drawn);
    assert_eq!(dropped_rects, []);
    // Each line between two paragraphs takes its 3 pt and twice its 6 pt space, 15 pt or 62.5
    // dots, so that the second paragraph lies that much lower and the third twice as much;
    // the paragraph after the group follows the third.
    let shift = drawn
        .iter()
        .zip(dropped)
        .map(|(d, p)| d - p)
        .collect::<Vec<_>>();
    assert_eq!(shift[0], 0);
    assert!((62..=63).contains(&shift[1]), "{shift:?}");
    assert!((124..=126).contains(&shift[2]), "{shift:?}");
    assert_eq!(shift[3], shift[2], "{shift:?}");
}

#[test]
fn draws_the_line_between_each_two_paragraphs_of_a_group_where_the_target_does() {
    let ([a, b, c, _], drawn) = between_group(BetweenBorders::Drawn);
    // Two lines of 3 pt, 12.5 dots drawn as 12, each between two paragraphs: none above the
    // first or below the last.
    let tops = drawn
        .iter()
        .map(|&(_, top, _, height)| (top, height))
        .collect::<Vec<_>>();
    assert_eq!(tops.len(), 2, "{drawn:?}");
    assert_eq!((tops[0].1, tops[1].1), (12, 12));
    assert_eq!(
        [a < tops[0].0, tops[0].0 < b, b < tops[1].0, tops[1].0 < c],
        [true; 4]
    );
}

#[test]
fn holds_the_room_of_a_border_in_the_box_of_the_line_next_to_it_where_the_target_does() {
    use crate::quirks::{BorderSpace, MultipleBaseline, SpaceBeforeAscent};
    let lay = |body: &str, rule: BorderSpace| {
        let target = crate::layout::testing::target_at(300, |p| {
            p.with_variant(rule)
                .with_variant(MultipleBaseline::DescentAboveExtra)
                .with_variant(SpaceBeforeAscent::RoundedApart)
        });
        let list = pass_with(body, (NORMAL, None), None, Numbering::default(), target).list;
        ['a', 'c'].map(|c| at(&list, c).1)
    };
    // A paragraph of 1.5 lines between two plain ones, with a border of 3 pt and 2 pt of
    // space, or with the same 5 pt (100 twips) as its own space before or after.
    let body = |properties: &str| {
        format!(
            "{}<w:p><w:pPr>{properties}</w:pPr><w:r><w:t>a</w:t></w:r></w:p>{}",
            p("b"),
            p("c")
        )
    };
    let spacing = |space: &str| format!(r#"<w:spacing {space} w:line="360" w:lineRule="auto"/>"#);
    for (border, space) in [("top", r#"w:before="100""#), ("bottom", r#"w:after="100""#)] {
        let bordered = body(&format!(
            r#"<w:pBdr><w:{border} w:val="single" w:sz="24" w:space="2"/></w:pBdr>{}"#,
            spacing("")
        ));
        let spaced = lay(&body(&spacing(space)), BorderSpace::Outside);
        let held = lay(&bordered, BorderSpace::Held);
        let outside = lay(&bordered, BorderSpace::Outside);
        // Held, the border's room is the line's space: the line lies where it lies below or
        // above that space. Outside, it lies a dot off. The next paragraph does not move.
        assert_eq!(held, spaced, "{border}");
        assert_eq!((outside[0] - spaced[0]).abs(), 1, "{border}");
        assert_eq!(outside[1], held[1], "{border}");
    }
}

#[test]
fn puts_the_top_line_with_its_start_and_room_rounded_apart_where_the_target_does() {
    use crate::quirks::TopBorderPlace;
    let lay = |side: &str, rule: TopBorderPlace| {
        let target = crate::layout::testing::target_at(300, |p| p.with_variant(rule));
        let body = format!(
            r#"<w:p><w:pPr><w:pBdr><w:top {side} w:space="2"/></w:pBdr></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#
        );
        let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
        let mut tops: Vec<i64> = rects(&list, 0).iter().map(|r| r.1).collect();
        tops.sort_unstable();
        (tops, at(&list, 'a'))
    };
    // The border starts at the margin, 72 pt or 300 dots of 0.24 pt. A line of 1 pt (4.17
    // dots) and 2 pt of space (8.33 dots) come to 12.5 dots, which round up to 13: less 8 and 4
    // dots, the line's top lies at 301. Two lines of 0.5 pt (2.08 dots) with a gap as wide and
    // the space come to 14.58 dots, 15 rounded: less 8 dots and three parts of 2 dots, the
    // first line lies at 301 and the second 4 dots below it.
    for (side, nearest, rounded_apart) in [
        (r#"w:val="single" w:sz="8""#, vec![300], vec![301]),
        (r#"w:val="double" w:sz="4""#, vec![300, 304], vec![301, 305]),
    ] {
        let (tops, text) = lay(side, TopBorderPlace::Nearest);
        assert_eq!(tops, nearest, "{side}");
        let (moved, moved_text) = lay(side, TopBorderPlace::RoundedApart);
        assert_eq!(moved, rounded_apart, "{side}");
        // The text below the border does not move.
        assert_eq!(moved_text, text, "{side}");
    }
}

/// 5 pt before and 10 pt after.
const SPACED: &str = r#"<w:spacing w:before="100" w:after="200"/>"#;

/// The fills, as their tops, bottoms and colors from the top down, of `paragraphs`, each shaded
/// in its color, or plain where that color is empty, with the spacing and indent that follow
/// it, on a target with the rule `rule` of the space after a fill.
fn space_after_fills(
    paragraphs: &[(&str, &str)],
    rule: SpaceAfterFill,
) -> Vec<(
    f_office_units::Length,
    f_office_units::Length,
    f_office_paint::Rgb,
)> {
    let target = crate::layout::testing::target_at(300, |p| p.with_variant(rule));
    let body = paragraphs
        .iter()
        .fold(String::new(), |mut out, (fill, spacing)| {
            let shading = if fill.is_empty() {
                String::new()
            } else {
                format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{fill}"/>"#)
            };
            let _ = write!(
                out,
                "<w:p><w:pPr>{shading}{spacing}</w:pPr><w:r><w:t>a</w:t></w:r></w:p>"
            );
            out
        });
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    (list.pages()[0].items().iter())
        .filter_map(|item| match item {
            Item::Rect(r) => Some((r.y, r.y + r.height, r.color)),
            _ => None,
        })
        .collect()
}

#[test]
fn fills_the_space_after_up_to_a_next_fill_where_the_target_does() {
    let (first, second, plain) = ("F8CBAD", "A9D08E", "");
    // Without the rule, the space between two fills stays unfilled.
    let pair = [(first, SPACED), (second, SPACED), (plain, SPACED)];
    let apart = space_after_fills(&pair, SpaceAfterFill::Unfilled);
    assert_eq!(apart.len(), 2);
    assert!(apart[0].1 < apart[1].0, "{apart:?}");
    // With it, the upper fill reaches down to the next fill's top, which stays, since the
    // next paragraph's space before is smaller than the space after.
    let reached = space_after_fills(&pair, SpaceAfterFill::ToNextFill);
    assert_eq!(reached, [(apart[0].0, apart[1].0, apart[0].2), apart[1]]);
    // So it does before a next fill of its own color, each fill in a rectangle of its own.
    let same = [(first, SPACED), (first, SPACED), (first, SPACED)];
    let three = space_after_fills(&same, SpaceAfterFill::Unfilled);
    let reached = space_after_fills(&same, SpaceAfterFill::ToNextFill);
    assert_eq!(
        reached,
        [
            (three[0].0, three[1].0, three[0].2),
            (three[1].0, three[2].0, three[1].2),
            three[2]
        ]
    );
}

#[test]
fn meets_a_next_fill_where_the_space_after_ends_and_only_in_one_border_group() {
    use f_office_units::Length;
    let (first, second, plain) = ("F8CBAD", "A9D08E", "");
    // 12 pt after, then 18 pt before: the fills meet where the space after ends. The upper one
    // reaches down 12 pt, and the next one up over the 6 pt of its space before beyond that.
    let larger = [
        (first, r#"<w:spacing w:before="0" w:after="240"/>"#),
        (second, r#"<w:spacing w:before="360" w:after="0"/>"#),
    ];
    let apart = space_after_fills(&larger, SpaceAfterFill::Unfilled);
    let meet = apart[1].0 - Length::from_points(6).unwrap();
    assert_eq!(meet - apart[0].1, Length::from_points(12).unwrap());
    assert_eq!(
        space_after_fills(&larger, SpaceAfterFill::ToNextFill),
        [
            (apart[0].0, meet, apart[0].2),
            (meet, apart[1].1, apart[1].2)
        ]
    );
    // A paragraph without a fill between them keeps both fills at their last lines, and so
    // does a next paragraph of another indent, of the same fill too.
    let indented = r#"<w:spacing w:before="100" w:after="200"/><w:ind w:left="720"/>"#;
    for unmet in [
        [(first, SPACED), (plain, SPACED), (second, SPACED)],
        [(first, SPACED), (first, indented), (plain, SPACED)],
    ] {
        assert_eq!(
            space_after_fills(&unmet, SpaceAfterFill::ToNextFill),
            space_after_fills(&unmet, SpaceAfterFill::Unfilled)
        );
    }
}

/// A table of one cell of 6000 twips without borders that holds `content`, and an empty
/// paragraph after it.
fn in_cell(content: &str) -> String {
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="6000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="6000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="6000" w:type="dxa"/></w:tcPr>{content}</w:tc></w:tr></w:tbl><w:p/>"#
    )
}

/// Where a test of the fills at lines puts its shaded paragraphs.
#[derive(Clone, Copy, Debug)]
enum Place {
    Body,
    Header,
    Cell,
    Frame,
    TextBox,
}

/// The body and the header that hold `blocks` at `place`: in the body, in the header, or in the
/// body in a table of one cell, in a frame 4 inches wide or in a text box of 4 by 2 inches without
/// insets, each 1 inch from the page's top and left edges.
fn placed(blocks: &str, place: Place) -> (String, Option<String>) {
    match place {
        Place::Body => (blocks.to_owned(), None),
        Place::Header => (p("b"), Some(blocks.to_owned())),
        Place::Cell => (in_cell(blocks), None),
        Place::Frame => {
            let frame = r#"<w:pPr><w:framePr w:w="5760" w:wrap="around" w:vAnchor="page" w:hAnchor="page" w:x="1440" w:y="1440"/>"#;
            (format!("{}<w:p/>", blocks.replace("<w:pPr>", frame)), None)
        }
        Place::TextBox => {
            let shape = AnchoredShape {
                across: ("page", 914_400),
                down: ("page", 914_400),
                size: (3_657_600, 1_828_800),
                wrap: "<wp:wrapNone/>",
                outline: None,
                text: Some(ShapeText {
                    blocks,
                    body: r#"<wps:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/>"#,
                }),
            };
            (format!("<w:p><w:r>{}</w:r></w:p>", shape.drawing()), None)
        }
    }
}

/// The rectangles of the first page of `blocks` at `place`, on a target at 300 dots an inch
/// with `rules` of the space after a fill and of a fill at lines.
fn placed_rects(
    blocks: &str,
    place: Place,
    (after, lines): (SpaceAfterFill, FillAtLines),
) -> Vec<(i64, i64, i64, i64)> {
    let target = crate::layout::testing::target_at(300, |p| {
        p.with_variant(after)
            .with_variant(lines)
            .with_variant(BetweenBorders::Drawn)
    });
    let (body, header) = placed(blocks, place);
    let list = pass_with(
        &body,
        (NORMAL, None),
        header.as_deref(),
        Numbering::default(),
        target,
    )
    .list;
    rects(&list, 0)
}

/// Two shaded paragraphs, each with 10 pt after, in a box of single lines of 0.5 pt 4 pt from
/// the text with a line between them, at `place`, on a target with `rule` that stops fills at
/// their lines: the fills, and the lines across the box from the top down, its top line, the
/// line between and its bottom line, each as its top and bottom in dots.
fn fills_at_line_between(rule: SpaceAfterFill, place: Place) -> (Vec<(i64, i64)>, Vec<(i64, i64)>) {
    let side = r#"w:val="single" w:sz="4" w:space="4" w:color="000000""#;
    let borders = format!(
        "<w:pBdr><w:top {side}/><w:left {side}/><w:bottom {side}/><w:right {side}/><w:between {side}/></w:pBdr>"
    );
    let paragraphs = ["F8CBAD", "A9D08E"]
        .iter()
        .fold(String::new(), |mut out, fill| {
            let _ = write!(
                out,
                r#"<w:p><w:pPr>{borders}<w:shd w:val="clear" w:color="auto" w:fill="{fill}"/><w:spacing w:before="0" w:after="200"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#
            );
            out
        });
    let mut shapes = placed_rects(&paragraphs, place, (rule, FillAtLines::Inside));
    shapes.sort_unstable_by_key(|r| r.1);
    // The fills are wide and tall, the lines across wide and thin, the side lines narrow.
    let (fills, across): (Vec<_>, Vec<_>) = shapes
        .into_iter()
        .filter(|r| r.2 > 100)
        .partition(|r| r.3 > 10);
    let ends = |shapes: Vec<(i64, i64, i64, i64)>| -> Vec<(i64, i64)> {
        shapes.into_iter().map(|(_, y, _, h)| (y, y + h)).collect()
    };
    (ends(fills), ends(across))
}

/// The fills and the lines of [`fills_at_line_between`] at `place` without the rule of the space
/// after a fill, after it asserts that they stop at the line between: the lower fill starts at
/// its bottom edge, and the upper one ends at its last line, above the line's space.
fn apart_at_line_between(place: Place) -> (Vec<(i64, i64)>, Vec<(i64, i64)>) {
    let (apart, lines) = fills_at_line_between(SpaceAfterFill::Unfilled, place);
    assert_eq!(
        (apart.len(), lines.len()),
        (2, 3),
        "{place:?} {apart:?} {lines:?}"
    );
    assert_eq!(apart[1].0, lines[1].1, "{place:?}");
    assert!(apart[0].1 < lines[1].0, "{place:?} {apart:?} {lines:?}");
    (apart, lines)
}

#[test]
fn meets_a_next_fill_at_the_line_between_them_where_the_target_does() {
    // In the body and in the header, the upper fill reaches down to the line's top edge, and
    // the lower one stays.
    for place in [Place::Body, Place::Header] {
        let (apart, lines) = apart_at_line_between(place);
        let (met, _) = fills_at_line_between(SpaceAfterFill::ToNextFill, place);
        assert_eq!(met, [(apart[0].0, lines[1].0), apart[1]], "{place:?}");
    }
}

#[test]
fn meets_a_next_fill_where_its_space_after_ends_in_a_cell_a_frame_or_a_text_box() {
    // The upper fill reaches down only over its 10 pt of space after, and the line's 4 pt of
    // space above it stays unfilled, each within a dot of 0.24 pt.
    for place in [Place::Cell, Place::Frame, Place::TextBox] {
        let (apart, lines) = apart_at_line_between(place);
        let (met, _) = fills_at_line_between(SpaceAfterFill::ToNextFill, place);
        assert_eq!((met[0].0, met[1]), (apart[0].0, apart[1]), "{place:?}");
        let (reach, unfilled) = (met[0].1 - apart[0].1, lines[1].0 - met[0].1);
        assert!((reach - du(200)).abs() <= du(5), "{place:?} {met:?}");
        assert!((unfilled - du(80)).abs() <= du(5), "{place:?} {lines:?}");
    }
}

/// The fill, the tallest shape, and the lines above and below it from the top down, of a
/// shaded paragraph with lines of 1 pt 2 pt from the text on `sides`, at `place`, on a target
/// with `rule`.
fn fill_and_lines(
    sides: &[&str],
    place: Place,
    rule: FillAtLines,
) -> ((i64, i64, i64, i64), Vec<(i64, i64, i64, i64)>) {
    let lines = sides.iter().fold(String::new(), |mut out, side| {
        let _ = write!(out, r#"<w:{side} w:val="single" w:sz="8" w:space="2"/>"#);
        out
    });
    let shaded = format!(
        r#"<w:p><w:pPr><w:pBdr>{lines}</w:pBdr><w:shd w:val="clear" w:color="auto" w:fill="DDEEFF"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#
    );
    let mut shapes = placed_rects(&shaded, place, (SpaceAfterFill::Unfilled, rule));
    shapes.sort_unstable_by_key(|r| r.3);
    let fill = shapes.pop().unwrap();
    shapes.sort_unstable_by_key(|r| r.1);
    (fill, shapes)
}

/// Asserts that at `place` the fill of a paragraph with a top and a bottom line of 1 pt (4 dots
/// of 0.24 pt) runs under them under `FillAtLines::Under`, from the top line's top to past the
/// bottom line's top, and lies inside them under `FillAtLines::Inside`, from the top line's
/// bottom to the bottom line's top, with the lines in the same places.
fn assert_fill_inside_lines(place: Place) {
    let both: &[&str] = &["top", "bottom"];
    let (under, lines) = fill_and_lines(both, place, FillAtLines::Under);
    let (top, bottom) = (lines[0], lines[1]);
    assert!(
        under.1 <= top.1 && under.1 + under.3 > bottom.1,
        "{place:?}"
    );
    let (inside, same) = fill_and_lines(both, place, FillAtLines::Inside);
    assert_eq!(same, lines, "{place:?}");
    let ends = (inside.1, inside.1 + inside.3);
    assert_eq!(ends, (top.1 + top.3, bottom.1), "{place:?}");
}

#[test]
fn stops_the_fill_at_the_inner_edges_of_its_own_lines_where_the_target_does() {
    assert_fill_inside_lines(Place::Body);
    // A side without its own line keeps its place.
    let (under, _) = fill_and_lines(&["top"], Place::Body, FillAtLines::Under);
    let (inside, lines) = fill_and_lines(&["top"], Place::Body, FillAtLines::Inside);
    assert_eq!(inside.1, lines[0].1 + lines[0].3);
    assert_eq!(inside.1 + inside.3, under.1 + under.3);
}

#[test]
fn stops_the_fill_at_its_lines_in_every_story_and_table_cell_where_the_target_does() {
    for place in [Place::Header, Place::Cell, Place::Frame, Place::TextBox] {
        assert_fill_inside_lines(place);
    }
}

/// The tops of the border lines of a paragraph with `props` and the text "h" of `size` half
/// points, with a top line and a bottom line of 0.75 pt with 3 pt of space, in the body or in
/// the header, under `edge`, and the place of the text.
fn text_edge_lines(
    edge: crate::quirks::BorderTextEdge,
    (size, props): (u32, &str),
    in_header: bool,
) -> (Vec<i64>, (i64, i64)) {
    let target = crate::layout::testing::target_at(300, |p| {
        p.with_variant(edge)
            .with_variant(crate::quirks::TopBorderPlace::RoundedApart)
    });
    let line = r#"w:val="single" w:sz="6" w:space="3""#;
    let bordered = format!(
        r#"<w:p><w:pPr><w:pBdr><w:top {line}/><w:bottom {line}/></w:pBdr>{props}<w:rPr><w:sz w:val="{size}"/></w:rPr></w:pPr><w:r><w:rPr><w:sz w:val="{size}"/></w:rPr><w:t>h</w:t></w:r></w:p>"#
    );
    let (body, header) = if in_header {
        (p("a"), Some(bordered.as_str()))
    } else {
        (bordered.clone(), None)
    };
    let list = pass_with(&body, (NORMAL, None), header, Numbering::default(), target).list;
    let mut tops: Vec<i64> = rects(&list, 0).iter().map(|r| r.1).collect();
    tops.sort_unstable();
    (tops, at(&list, 'h'))
}

#[test]
fn places_border_lines_from_the_rounded_text_edge_where_the_target_does() {
    use crate::quirks::BorderTextEdge::{Exact, Rounded};
    // In dots of 0.24 pt, the border's width and space are 3.125 and 12.5, 15.625 together,
    // 16 rounded. The text of the fake font at 11 pt ascends 36.667 dots and descends 9.167,
    // 37 and 9 rounded, on a line of 45.833: 15.625 + 45.833 rounds to 61, and 61 - 37 - 9 = 15
    // is less than 16. The top line's text edge lies 15 dots below the place before the
    // border, the body's top at 300, and the line its 3 dots and the space's 12 above it, at
    // 300. The content start, 315.625 rounded up, puts it at 301. The bottom line lies 12 dots
    // below the text edge, 15 dots above the rounded outer edge 300 + 15.625 + 45.833 +
    // 15.625 = 377.083: at 374, which the nearest dot below the space gives too.
    let single = (22, "");
    let (rounded, text) = text_edge_lines(Rounded, single, false);
    assert_eq!(rounded, [300, 374]);
    let (exact, exact_text) = text_edge_lines(Exact, single, false);
    assert_eq!(exact, [301, 374]);
    assert_eq!(text, exact_text);
    // At 10 pt, 33.333 and 8.333 dots, 33 and 8 rounded, on a line of 41.667: 57 - 41 = 16, so
    // both edges lie 16 dots inside the outer edges. The bottom line lies at 373 - 16 + 12 =
    // 369; the nearest dot below the space, 357.292 + 12.5, is 370.
    let (rounded, text) = text_edge_lines(Rounded, (20, ""), false);
    assert_eq!(rounded, [301, 369]);
    let (exact, exact_text) = text_edge_lines(Exact, (20, ""), false);
    assert_eq!(exact, [301, 370]);
    assert_eq!(text, exact_text);
}

/// The top of the highest border line of a paragraph of one line of the text "h" at 11 pt in
/// the body, with a top line of 0.75 pt with 3 pt of space and, with `bottom`, the same bottom
/// line, under `BorderTextEdge::Rounded` and `BorderSpace::Held`.
fn held_top_line(bottom: bool) -> i64 {
    let target = crate::layout::testing::target_at(300, |p| {
        p.with_variant(crate::quirks::BorderTextEdge::Rounded)
            .with_variant(crate::quirks::BorderSpace::Held)
    });
    let line = r#"w:val="single" w:sz="6" w:space="3""#;
    let under = if bottom {
        format!("<w:bottom {line}/>")
    } else {
        String::new()
    };
    let body = format!(
        r#"<w:p><w:pPr><w:pBdr><w:top {line}/>{under}</w:pBdr><w:rPr><w:sz w:val="22"/></w:rPr></w:pPr><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>h</w:t></w:r></w:p>"#
    );
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    rects(&list, 0).iter().map(|r| r.1).min().unwrap()
}

#[test]
fn takes_the_held_bottom_room_into_the_rounded_text_edge_of_a_single_line() {
    // In dots of 0.24 pt, as above: the outer edge lies 16 dots below the place before the
    // border, 300, and a line of 45.833 dots with the top border's 15.625 rounds to 61, less
    // 37 and 9, 15. A top line alone lies at 300 + 15 - 12 - 3 = 300. With a bottom line, the
    // box of the one line also holds the bottom border's 15.625 dots below its text:
    // 77.083 rounds to 77, less 46, 31, so the outer edge's 16 sets the text edge, and the top
    // line lies at 301.
    assert_eq!(held_top_line(false), 300);
    assert_eq!(held_top_line(true), 301);
}

#[test]
fn places_an_at_least_top_line_from_the_rounded_text_edge_in_a_header() {
    use crate::quirks::BorderTextEdge::{Exact, Rounded};
    // A minimum of 16.5 pt, 68.75 dots, gives the 10 pt line 27.083 dots of extra room. The
    // border's room with it, 42.708, rounds to 43, and the line's height with the room, 84.375,
    // to 84, less 33 and 8: 43. The header's place before the border is 150, so the text edge
    // lies at 193 and the top line at 193 - 15 = 178. On the text's single line, the baseline
    // 150 + 76.042 rounded less 48.958 rounded puts it at 177.
    let least = (20, r#"<w:spacing w:line="330" w:lineRule="atLeast"/>"#);
    let (rounded, text) = text_edge_lines(Rounded, least, true);
    assert_eq!(rounded[0], 178);
    let (exact, exact_text) = text_edge_lines(Exact, least, true);
    assert_ne!(exact[0], rounded[0]);
    // The text's line does not move.
    assert_eq!(text, exact_text);
}

/// The top of the bottom border line of 0.75 pt with 3 pt of space of a paragraph of the text
/// "h" at 11 pt and the automatic spacing `line`, under `rule`, and the place of the text.
fn multiple_bottom_line(
    rule: crate::quirks::MultipleBottomBorder,
    line: u32,
) -> (Vec<i64>, (i64, i64)) {
    let target = crate::layout::testing::target_at(300, |p| p.with_variant(rule));
    let body = format!(
        r#"<w:p><w:pPr><w:pBdr><w:bottom w:val="single" w:sz="6" w:space="3"/></w:pBdr><w:spacing w:line="{line}" w:lineRule="auto"/><w:rPr><w:sz w:val="22"/></w:rPr></w:pPr><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>h</w:t></w:r></w:p>"#
    );
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    let tops = rects(&list, 0).iter().map(|r| r.1).collect();
    (tops, at(&list, 'h'))
}

/// The tops of the bottom border line of a one-line paragraph of the fake font at 11 pt with the
/// spacing `spacing` (the attributes of its `w:spacing`), below a plain line and above another,
/// on the test target at 300 dots that `change` makes.
fn spaced_bottom_line(
    change: impl FnOnce(&crate::profile::Profile) -> crate::profile::Profile,
    spacing: &str,
) -> Vec<i64> {
    let target = crate::layout::testing::target_at(300, change);
    let body = format!(
        r#"<w:p><w:pPr><w:spacing w:after="0"/><w:rPr><w:sz w:val="22"/></w:rPr></w:pPr><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>a</w:t></w:r></w:p><w:p><w:pPr><w:pBdr><w:bottom w:val="single" w:sz="6" w:space="3"/></w:pBdr><w:spacing {spacing}/><w:rPr><w:sz w:val="22"/></w:rPr></w:pPr><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>h</w:t></w:r></w:p>{}"#,
        p("n")
    );
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    rects(&list, 0).iter().map(|r| r.1).collect()
}

/// The tops of the bottom border line of a one-line paragraph of 1.4 lines with the space after
/// `after` in twips, below a plain line and above another, under `rule`.
fn spaced_multiple_bottom_line(rule: crate::quirks::MultipleBottomBorder, after: u32) -> Vec<i64> {
    spaced_bottom_line(
        |p| p.with_variant(rule),
        &format!(r#"w:after="{after}" w:line="336" w:lineRule="auto""#),
    )
}

/// The tops of the bottom border line of a one-line paragraph of single spacing with the space
/// after `after` in twips, below a plain line and above another, from the rounded text edge with
/// the space after's part `joined`.
fn spaced_single_bottom_line(
    joined: crate::quirks::BottomBorderSpaceAfter,
    after: u32,
) -> Vec<i64> {
    spaced_bottom_line(
        |p| {
            p.with_variant(crate::quirks::BorderTextEdge::Rounded)
                .with_variant(joined)
        },
        &format!(r#"w:after="{after}""#),
    )
}

#[test]
fn joins_the_space_after_to_the_room_of_the_bottom_line_of_single_spacing_where_the_target_does() {
    use crate::quirks::BottomBorderSpaceAfter::{Apart, Joined};
    // In dots of 0.24 pt, the bordered line of the fake font at 11 pt below a single line
    // starts at 345.833 and its box ends at 391.667, its ascent 36.667 and descent 9.167
    // rounding to 37 and 9. Apart, the outer edge 407.292 rounds to 407 and the room is the
    // smaller of 15.625 rounded, 16, and 61.458 rounded less 37 and 9, 15: the text edge lies at
    // 392 and the line its space's 12 dots below it, at 404. A space after of 12.5 pt, 52.083
    // dots, joined to the border's width and space, 67.708 together: the outer edge 459.375
    // rounds to 459, and the room is 67.708 rounded, 68, and 113.542 rounded less 37 and 9, also
    // 68; the text edge lies at 391 and the line at 403.
    assert_eq!(spaced_single_bottom_line(Apart, 250), [404]);
    assert_eq!(spaced_single_bottom_line(Joined, 250), [403]);
    assert_eq!(spaced_single_bottom_line(Joined, 0), [404]);
}

#[test]
fn joins_the_space_after_to_the_room_of_the_bottom_line_of_multiple_spacing() {
    use crate::quirks::MultipleBottomBorder::FromTextEdge;
    // In dots of 0.24 pt, the bordered line of 1.4 lines below a single line of the fake font
    // at 11 pt starts at 345.833 and its box ends at 410. Without a space after, the outer edge
    // 425.625 rounds to 426 and the room is 16: the text edge lies at 410 and the line its
    // space's 12 dots below it, at 422. A space after of 5 pt, 20.833 dots, joins the border's
    // width and space, 36.458 together: the outer edge 446.458 rounds to 446, and the room is
    // 54.792 rounded less 18, 37, and 100.625 rounded less 37, 9 and 18, also 37; the text edge
    // lies at 409 and the line at 421.
    assert_eq!(spaced_multiple_bottom_line(FromTextEdge, 0), [422]);
    assert_eq!(spaced_multiple_bottom_line(FromTextEdge, 100), [421]);
}

#[test]
fn places_the_bottom_line_of_multiple_spacing_from_the_rounded_text_edge_where_the_target_does() {
    use crate::quirks::MultipleBottomBorder::{FromTextEdge, Nearest};
    // In dots of 0.24 pt, 1.4 lines of the fake font at 11 pt are 64.167 dots, 18.333 more
    // than its ascent of 36.667 and descent of 9.167: the box of the line from the body's top
    // at 300 ends at 364.167. The border's width and space are 3.125 and 12.5, 15.625
    // together. The nearest dot below the space, 376.667, is 377. From the rounded text edge,
    // the outer edge 379.792 rounds to 380; the room is 33.958 rounded less 18.333 rounded,
    // 34 - 18 = 16, and 79.792 rounded less 37, 9 and 18, also 16; the text edge lies at 364
    // and the line its space's 12 dots below it, at 376.
    let (nearest, text) = multiple_bottom_line(Nearest, 336);
    assert_eq!(nearest, [377]);
    let (rounded, rounded_text) = multiple_bottom_line(FromTextEdge, 336);
    assert_eq!(rounded, [376]);
    // The text's line does not move.
    assert_eq!(text, rounded_text);
    // Below single spacing the line keeps the nearest dot.
    assert_eq!(
        multiple_bottom_line(FromTextEdge, 216).0,
        multiple_bottom_line(Nearest, 216).0
    );
}

#[test]
fn places_the_top_line_of_a_header_paragraph_rounded_apart_where_the_target_does() {
    use crate::quirks::TopBorderPlace;
    let lay = |rule: TopBorderPlace| {
        let target = crate::layout::testing::target_at(300, |p| p.with_variant(rule));
        let header = r#"<w:p><w:pPr><w:pBdr><w:top w:val="single" w:sz="8" w:space="2"/></w:pBdr></w:pPr><w:r><w:t>h</w:t></w:r></w:p>"#;
        let list = pass_with(
            p("a").as_str(),
            (NORMAL, None),
            Some(header),
            Numbering::default(),
            target,
        )
        .list;
        rects(&list, 0).iter().map(|r| r.1).collect::<Vec<i64>>()
    };
    // The header starts 36 pt or 150 dots down the page. A line of 1 pt with 2 pt of space, 12.5
    // dots together, has a room of 4 + 8 dots: 150 plus 12.5 rounded up, less 12, puts it at
    // dot 151, as in the body, and the nearest dot at 150.
    assert_eq!(lay(TopBorderPlace::RoundedApart), vec![151]);
    assert_eq!(lay(TopBorderPlace::Nearest), vec![150]);
}

#[test]
fn rounds_the_start_apart_from_the_space_before_and_the_border() {
    use crate::quirks::TopBorderPlace;
    let lay = |rule: TopBorderPlace| {
        let target = crate::layout::testing::target_at(300, |p| p.with_variant(rule));
        let body = concat!(
            r#"<w:p><w:pPr><w:spacing w:line="250" w:lineRule="exact"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:pBdr><w:top w:val="single" w:sz="36" w:space="4"/></w:pBdr>"#,
            r#"<w:spacing w:before="5" w:line="300" w:lineRule="exact"/></w:pPr><w:r><w:t>b</w:t></w:r></w:p>"#,
        );
        let list = pass_with(body, (NORMAL, None), None, Numbering::default(), target).list;
        rects(&list, 0).iter().map(|r| r.1).collect::<Vec<i64>>()
    };
    // The first paragraph, exactly 12.5 pt or 52.08 dots of 0.24 pt, ends at 352.08 dots. The
    // second has 5 twips (1.04 dots) of space before and a line of 4.5 pt (18.75 dots) with 4
    // pt of space (16.67 dots), whose room is 18 + 16 dots. Its start rounds to 352 and the
    // space before, the line and its space, 36.46 dots, round to 36: less 34, the line lies at
    // 354. At the nearest dot of the place before the border, 353.13, it lies at 353; rounded
    // together, 388.54 dots up to 389 less 34, it would lie at 355.
    assert_eq!(lay(TopBorderPlace::RoundedApart), vec![354]);
    assert_eq!(lay(TopBorderPlace::Nearest), vec![353]);
}

#[test]
fn cuts_the_width_of_a_border_to_whole_twips_where_the_target_does() {
    // Top borders of 3 and 25 eighths, and of 6 eighths in a medium gap style, on a device of
    // 600 dots an inch, where a dot is 0.12 pt.
    let boxed = |style: &str, eighths: u32| {
        format!(
            r#"<w:p><w:pPr><w:pBdr><w:top w:val="{style}" w:sz="{eighths}"/></w:pBdr></w:pPr><w:r><w:t>a</w:t></w:r></w:p>{}"#,
            p("b")
        )
    };
    let body = [
        boxed("single", 3),
        boxed("single", 25),
        boxed("thinThickMediumGap", 6),
    ]
    .concat();
    let lay = |unit| {
        let target = crate::layout::testing::target_at(600, |p| p.with_variant(unit));
        let dot = target.0.dots(1).units();
        let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
        // The height of each line in dots of the device.
        list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| {
                if let Item::Rect(rect) = item {
                    Some(rect.height.units() / dot)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
    };
    // In eighths, 3 eighths are 3.125 dots and 25 eighths 26.04, rounded down to 3 and 26. In
    // whole twips, 7.5 and 62.5 twips are 7 and 62, 2.92 and 25.83 dots, so 2 and 25. The
    // medium gap style's thick line of 6 eighths is 15 twips in both, and its thin line, half
    // of it, 3.125 dots: cut on its own it would be 7 twips and 2 dots.
    assert_eq!(lay(BorderWidthUnit::EighthPoints), [3, 26, 6, 3]);
    assert_eq!(lay(BorderWidthUnit::WholeTwips), [2, 25, 6, 3]);
}

#[test]
fn drops_the_border_of_the_empty_paragraph_that_ends_a_section_where_the_target_does() {
    // A bottom line on the empty paragraph that ends the first section, on an empty paragraph
    // that ends none, and on a paragraph with text that ends the second section. Each section
    // starts on a new page.
    let bottom = r#"<w:pBdr><w:bottom w:val="single" w:sz="4" w:space="1"/></w:pBdr>"#;
    let body = format!(
        "{}<w:p><w:pPr>{bottom}<w:sectPr/></w:pPr></w:p><w:p><w:pPr>{bottom}</w:pPr></w:p>{}<w:p><w:pPr>{bottom}<w:sectPr/></w:pPr><w:r><w:t>c</w:t></w:r></w:p>{}<w:sectPr/>",
        p("a"),
        p("b"),
        p("d")
    );
    let lay = |rule| {
        let target = on_base_with(|p| p.with_variant(rule));
        let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
        (0..list.pages().len())
            .map(|page| rects(&list, page).len())
            .collect::<Vec<_>>()
    };
    // The lines of each page: the first section's end on page 1, and the two paragraphs of the
    // second section on page 2. Only the line of the empty paragraph that ends a section goes.
    assert_eq!(lay(SectionEndBorders::Drawn), [1, 2, 0]);
    assert_eq!(lay(SectionEndBorders::Dropped), [0, 2, 0]);
}

#[test]
fn stacks_the_lines_of_a_compound_bottom_border_in_whole_dots_where_the_target_does() {
    // A double bottom border of 0.875 pt: three parts of 3.65 dots each of the test device.
    let body = r#"<w:p><w:pPr><w:pBdr><w:bottom w:val="double" w:sz="7" w:space="1"/></w:pBdr></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#;
    let lay = |rule| {
        let target = on_base_with(|p| p.with_variant(rule));
        let dot = target.0.dots(1).units();
        let list = pass_with(body, (NORMAL, None), None, Numbering::default(), target).list;
        let mut lines: Vec<(i64, i64)> = list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Rect(r) => Some((r.y.units() / dot, r.height.units() / dot)),
                _ => None,
            })
            .collect();
        lines.sort_unstable();
        (
            lines[0].0,
            lines[1].0 - lines[0].0,
            (lines[0].1, lines[1].1),
        )
    };
    let (first, gap, heights) = lay(BottomBorderParts::Stacked);
    // Stacked, the second line lies the first line and the gap below the first, each rounded
    // down to 3 dots; each line is 3 dots thick.
    assert_eq!((gap, heights), (6, (3, 3)));
    // At its own offset of 7.29 dots, rounded to the nearest dot, the second line lies 7 or 8
    // dots below the first, which stays where it was.
    let (nearest_first, nearest_gap, nearest_heights) = lay(BottomBorderParts::Nearest);
    assert_eq!((nearest_first, nearest_heights), (first, heights));
    assert!(nearest_gap == 7 || nearest_gap == 8, "{nearest_gap}");
}

#[test]
fn keeps_the_fill_of_a_bottom_side_without_a_line_where_the_target_stacks_the_lines() {
    // A shaded paragraph whose bottom side of none keeps its 3 pt of space, 12.5 dots, inside
    // which the fill ends.
    let body = r#"<w:p><w:pPr><w:pBdr><w:bottom w:val="none" w:sz="0" w:space="3"/></w:pBdr><w:shd w:val="clear" w:color="auto" w:fill="DDEEFF"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#;
    let lay = |rule| {
        let target = crate::layout::testing::target_at(300, |p| {
            p.with_variant(NoneBorders::KeepSpace)
                .with_variant(FillAtLines::Inside)
                .with_variant(rule)
        });
        let list = pass_with(body, (NORMAL, None), None, Numbering::default(), target).list;
        list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Rect(r) => Some((r.y.units(), r.height.units())),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    // The side has no line to stack, so the fill ends at the same place, off the dots.
    let nearest = lay(BottomBorderParts::Nearest);
    assert_eq!(nearest.len(), 1);
    assert_eq!(lay(BottomBorderParts::Stacked), nearest);
}

#[test]
fn border_groups_split_when_outer_indents_differ_and_merge_when_they_match() {
    let bdr = r#"<w:pBdr><w:top w:val="single" w:sz="12" w:space="2"/><w:bottom w:val="single" w:sz="12" w:space="2"/></w:pBdr>"#;
    let second_y = |ind1: &str, ind2: &str| {
        let body = format!(
            "<w:p><w:pPr>{bdr}{ind1}</w:pPr><w:r><w:t>a</w:t></w:r></w:p><w:p><w:pPr>{bdr}{ind2}</w:pPr><w:r><w:t>b</w:t></w:r></w:p>"
        );
        let list = lay_out(&body, NORMAL, None);
        at(&list, 'b').1
    };
    let merged = second_y("", "");
    // Positive firstLine indent and matching outer edge (left=360 vs left=720 hanging=360) merge.
    assert_eq!(second_y("", r#"<w:ind w:firstLine="360"/>"#), merged);
    assert_eq!(
        second_y(
            r#"<w:ind w:left="360"/>"#,
            r#"<w:ind w:left="720" w:hanging="360"/>"#
        ),
        merged
    );
    // Differing outer left or right edges split the group, adding bottom + top border rooms.
    let split_left = second_y("", r#"<w:ind w:left="720"/>"#);
    let split_right = second_y("", r#"<w:ind w:right="720"/>"#);
    let split_hanging = second_y("", r#"<w:ind w:left="720" w:hanging="360"/>"#);
    assert!(split_left > merged);
    assert_eq!(split_right, split_left);
    assert_eq!(split_hanging, split_left);
}

fn count_object_starts(
    ppr: &str,
    mode: Option<u32>,
    runs_xml: &str,
    kind: crate::grid::ObjectStart,
) -> usize {
    let body = format!("<w:p><w:pPr>{ppr}</w:pPr>{runs_xml}</w:p>");
    let target = crate::layout::testing::target_at(600, Clone::clone);
    let pass = pass_with(&body, (NORMAL, mode), None, Numbering::default(), target);
    pass.lines
        .iter()
        .flat_map(|line| &line.drawn)
        .filter(|glyph| glyph.object_start == Some(kind))
        .count()
}

#[test]
fn pre_mode_15_shaded_and_bordered_paragraphs_omit_512_char_piece_splits() {
    use crate::grid::ObjectStart;

    let words: String = (1..=145)
        .map(|n| format!("k{n:03}"))
        .collect::<Vec<_>>()
        .join(" ");
    let run = format!(
        r#"<w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="20"/></w:rPr><w:t>{words}</w:t></w:r>"#
    );
    let shd_tint = r#"<w:shd w:val="clear" w:color="auto" w:fill="F8FCFF"/>"#;
    let cases = [
        ("m14 plain", "", Some(14), 1),
        (
            "m14 white shd",
            r#"<w:shd w:val="clear" w:color="auto" w:fill="FFFFFF"/>"#,
            Some(14),
            0,
        ),
        ("m14 tint shd", shd_tint, Some(14), 0),
        (
            "m14 pct10 shd",
            r#"<w:shd w:val="pct10" w:color="000000" w:fill="auto"/>"#,
            Some(14),
            0,
        ),
        (
            "m14 top bdr",
            r#"<w:pBdr><w:top w:val="single" w:sz="4" w:space="1" w:color="000000"/></w:pBdr>"#,
            Some(14),
            0,
        ),
        (
            "m14 bar bdr",
            r#"<w:pBdr><w:bar w:val="single" w:sz="4" w:space="1" w:color="000000"/></w:pBdr>"#,
            Some(14),
            0,
        ),
        ("m12 tint shd", shd_tint, Some(12), 0),
        ("unset tint shd", shd_tint, None, 0),
        (
            "m14 auto shd",
            r#"<w:shd w:val="clear" w:color="auto" w:fill="auto"/>"#,
            Some(14),
            1,
        ),
        (
            "m14 nil shd",
            r#"<w:shd w:val="nil" w:color="auto" w:fill="F8FCFF"/>"#,
            Some(14),
            1,
        ),
        (
            "m14 none bdr",
            r#"<w:pBdr><w:bottom w:val="none" w:sz="0" w:space="0" w:color="auto"/></w:pBdr>"#,
            Some(14),
            1,
        ),
        ("m15 tint shd", shd_tint, Some(15), 2),
        (
            "m15 bottom bdr",
            r#"<w:pBdr><w:bottom w:val="single" w:sz="4" w:space="1" w:color="000000"/></w:pBdr>"#,
            Some(15),
            2,
        ),
    ];
    for (label, ppr, mode, expected) in cases {
        assert_eq!(
            count_object_starts(ppr, mode, &run, ObjectStart::Piece),
            expected,
            "{label}"
        );
    }
    let half: String = (1..=61)
        .map(|n| format!("k{n:03}"))
        .collect::<Vec<_>>()
        .join(" ");
    let two_runs = format!(
        r#"<w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="20"/></w:rPr><w:t xml:space="preserve">{half} </w:t></w:r><w:r w:rsidR="001A7C29"><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="20"/></w:rPr><w:t>{half}</w:t></w:r>"#
    );
    assert_eq!(
        count_object_starts(shd_tint, Some(14), &two_runs, ObjectStart::Run),
        1
    );
}

#[test]
fn pre_mode_15_nil_and_spacer_borders_omit_512_char_piece_splits() {
    use crate::grid::ObjectStart;

    let words: String = (1..=145)
        .map(|n| format!("k{n:03}"))
        .collect::<Vec<_>>()
        .join(" ");
    let run = format!(
        r#"<w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="20"/></w:rPr><w:t>{words}</w:t></w:r>"#
    );
    let cases = [
        ("m14 empty pBdr", r"<w:pBdr/>", Some(14), 1),
        (
            "m14 none space=6 bdr",
            r#"<w:pBdr><w:bottom w:val="none" w:space="6"/></w:pBdr>"#,
            Some(14),
            0,
        ),
        (
            "m14 nil top bdr",
            r#"<w:pBdr><w:top w:val="nil"/></w:pBdr>"#,
            Some(14),
            0,
        ),
        (
            "m14 nil bottom bdr",
            r#"<w:pBdr><w:bottom w:val="nil"/></w:pBdr>"#,
            Some(14),
            0,
        ),
        (
            "m14 nil left bdr",
            r#"<w:pBdr><w:left w:val="nil"/></w:pBdr>"#,
            Some(14),
            0,
        ),
        (
            "m14 nil right bdr",
            r#"<w:pBdr><w:right w:val="nil"/></w:pBdr>"#,
            Some(14),
            0,
        ),
        (
            "m14 nil between bdr",
            r#"<w:pBdr><w:between w:val="nil"/></w:pBdr>"#,
            Some(14),
            0,
        ),
        (
            "m14 nil bar bdr",
            r#"<w:pBdr><w:bar w:val="nil"/></w:pBdr>"#,
            Some(14),
            0,
        ),
        (
            "m12 nil bottom bdr",
            r#"<w:pBdr><w:bottom w:val="nil"/></w:pBdr>"#,
            Some(12),
            0,
        ),
        (
            "m15 nil bottom bdr",
            r#"<w:pBdr><w:bottom w:val="nil"/></w:pBdr>"#,
            Some(15),
            2,
        ),
    ];
    for (label, ppr, mode, expected) in cases {
        assert_eq!(
            count_object_starts(ppr, mode, &run, ObjectStart::Piece),
            expected,
            "{label}"
        );
    }
}

#[test]
fn character_border_expands_non_blank_line_ascent_and_descent() {
    let ys = |body: &str| {
        let list = lay_out(body, NORMAL, Some(15));
        (at(&list, 'A').1, at(&list, 'B').1, at(&list, 'C').1)
    };
    let single_plain = ys(&format!("{}{}{}", p("A"), p("B"), p("C")));
    // At 300 dpi (25 dots per 6 pt), a 6 pt character border (`sz=48`) adds 25 dots above and
    // 25 dots below under single spacing, shifting B by +25 and C by +50.
    let single_bordered = ys(&format!(
        r#"{}<w:p><w:r><w:rPr><w:bdr w:val="single" w:sz="48" w:space="0"/></w:rPr><w:t>B</w:t></w:r></w:p>{}"#,
        p("A"),
        p("C"),
    ));
    assert_eq!(single_bordered.0, single_plain.0);
    assert_eq!(single_bordered.1 - single_plain.1, 25);
    assert_eq!(single_bordered.2 - single_plain.2, 50);
    // Under 1.5x spacing (`line=360`), B stays shifted by +25 dots while C shifts by +75 dots.
    let sp = r#"<w:pPr><w:spacing w:line="360" w:lineRule="auto"/></w:pPr>"#;
    let mult_plain = ys(&format!(
        r"<w:p>{sp}<w:r><w:t>A</w:t></w:r></w:p><w:p>{sp}<w:r><w:t>B</w:t></w:r></w:p><w:p>{sp}<w:r><w:t>C</w:t></w:r></w:p>"
    ));
    let mult_bordered = ys(&format!(
        r#"<w:p>{sp}<w:r><w:t>A</w:t></w:r></w:p><w:p>{sp}<w:r><w:rPr><w:bdr w:val="single" w:sz="48" w:space="0"/></w:rPr><w:t>B</w:t></w:r></w:p><w:p>{sp}<w:r><w:t>C</w:t></w:r></w:p>"#
    ));
    assert_eq!(mult_bordered.1 - mult_plain.1, 25);
    assert_eq!(mult_bordered.2 - mult_plain.2, 75);
    // An empty paragraph carrying pPr/rPr/bdr adds zero room.
    let empty_plain = lay_out(&format!("{}<w:p/>{}", p("A"), p("C")), NORMAL, Some(15));
    let empty_bdr = lay_out(
        &format!(
            r#"{}<w:p><w:pPr><w:rPr><w:bdr w:val="single" w:sz="48" w:space="0"/></w:rPr></w:pPr></w:p>{}"#,
            p("A"),
            p("C"),
        ),
        NORMAL,
        Some(15),
    );
    assert_eq!(at(&empty_bdr, 'C').1, at(&empty_plain, 'C').1);
    // Whitespace glyphs (including U+00A0 non-breaking space) add zero character border room.
    let nbsp_bdr = ys(&format!(
        r#"{}<w:p><w:r><w:t>B</w:t></w:r><w:r><w:rPr><w:bdr w:val="single" w:sz="48" w:space="0"/></w:rPr><w:t>&#160;</w:t></w:r></w:p>{}"#,
        p("A"),
        p("C"),
    ));
    assert_eq!(nbsp_bdr, single_plain);
}

#[test]
fn underline_words_splits_text_objects_at_spaces() {
    use crate::grid::ObjectStart;
    use crate::quirks::UnderlineForms;

    let run = |u_val: &str| {
        format!(
            r#"<w:p><w:r><w:rPr><w:u w:val="{u_val}"/><w:sz w:val="28"/></w:rPr><w:t xml:space="preserve">alpha beta  gamma</w:t></w:r></w:p>"#
        )
    };
    let count = |u_val: &str, mode: Option<u32>| {
        let (device, quirks) =
            crate::layout::testing::target_at(600, |p| p.with_variant(UnderlineForms::ByKind));
        let shaper =
            crate::text::ShaperSettings::base_with(|p| p.with_variant(UnderlineForms::ByKind));
        let fonts = (&crate::layout::testing::Fake as &dyn crate::Fonts, shaper);
        let pass = crate::layout::testing::pass_on(
            &run(u_val),
            (NORMAL, mode),
            None,
            Numbering::default(),
            (device, quirks, crate::EarlierPass::default()),
            &fonts,
        );
        pass.lines
            .iter()
            .flat_map(|line| &line.drawn)
            .filter(|glyph| glyph.object_start == Some(ObjectStart::Alone))
            .count()
    };
    for mode in [Some(14), Some(15)] {
        assert_eq!(count("words", mode), 2);
        for other in ["single", "double", "none"] {
            assert_eq!(count(other, mode), 0);
        }
    }
}

#[test]
fn paragraph_border_shadow_doubles_vertical_room() {
    let ys = |shadow: &str| {
        let body = format!(
            concat!(
                r#"<w:p><w:r><w:t>A</w:t></w:r></w:p>"#,
                r#"<w:p><w:pPr><w:pBdr>"#,
                r#"<w:top w:val="single" w:sz="24" w:space="1"{shadow}/>"#,
                r#"<w:bottom w:val="single" w:sz="24" w:space="1"{shadow}/>"#,
                r#"</w:pBdr></w:pPr><w:r><w:t>B</w:t></w:r></w:p>"#,
                r#"<w:p><w:r><w:t>C</w:t></w:r></w:p>"#,
            ),
            shadow = shadow,
        );
        let list = lay_out(&body, NORMAL, Some(15));
        (at(&list, 'A').1, at(&list, 'B').1, at(&list, 'C').1)
    };
    let plain = ys("");
    let shadowed = ys(r#" w:shadow="1""#);
    // At 300 dpi (0.24 pt per dot), a 3 pt border (`sz=24`) with `w:shadow="1"` adds 3 pt
    // (12.5 -> 12/13 dots) above B and 3 pt below B (25 dots = 6 pt total at C).
    assert_eq!(shadowed.0, plain.0);
    assert!(shadowed.1 > plain.1 + 11 && shadowed.1 <= plain.1 + 13);
    assert_eq!(shadowed.2 - plain.2, 25);
}

fn run_border_glyph_x(list: &f_office_paint::DisplayList, ch: char) -> f_office_units::Length {
    list.pages()[0]
        .items()
        .iter()
        .find_map(|item| match item {
            Item::Glyphs(g) => g
                .glyphs
                .iter()
                .zip(g.text.chars())
                .find_map(|(gl, c)| (c == ch).then_some(gl.x)),
            _ => None,
        })
        .unwrap()
}

fn run_border_rects(list: &f_office_paint::DisplayList) -> Vec<f_office_paint::Rect> {
    list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) => Some(r.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn inline_run_border_adds_horizontal_padding_and_draws_four_sided_box() {
    use f_office_paint::Rgb;
    use f_office_units::Length;

    let run = |bdr: &str, text: &str| {
        format!(r#"<w:r><w:rPr>{bdr}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    };
    let run_pass = |bdr: &str| {
        let body = format!(
            "<w:p>{}{}{}</w:p>",
            run("", "A"),
            run(bdr, "B"),
            run("", "C")
        );
        let target = crate::layout::testing::target_at(600, Clone::clone);
        pass_with(
            &body,
            (NORMAL, Some(15)),
            None,
            Numbering::default(),
            target,
        )
    };
    let plain = run_pass("");
    let dot = Length::from_units(12 * Length::UNITS_PER_POINT / 100);
    let cases = [
        (
            r#"<w:bdr w:val="single" w:sz="8" w:space="2" w:color="1F4E79"/>"#,
            24,
            12,
        ),
        (
            r#"<w:bdr w:val="none" w:sz="24" w:space="4" w:color="auto"/>"#,
            33,
            0,
        ),
        (
            r#"<w:bdr w:val="single" w:sz="0" w:space="0" w:color="auto"/>"#,
            0,
            12,
        ),
        (
            r#"<w:bdr w:val="single" w:sz="8" w:space="0" w:shadow="1"/>"#,
            16,
            16,
        ),
    ];
    for (bdr, pad_dots, rect_count) in cases {
        let pass = run_pass(bdr);
        assert_eq!(
            run_border_glyph_x(&pass.list, 'B') - run_border_glyph_x(&plain.list, 'B'),
            dot * pad_dots,
            "{bdr}"
        );
        assert_eq!(
            run_border_glyph_x(&pass.list, 'C') - run_border_glyph_x(&plain.list, 'C'),
            dot * (pad_dots * 2),
            "{bdr}"
        );
        assert_eq!(run_border_rects(&pass.list).len(), rect_count, "{bdr}");
    }
    let colored = run_pass(r#"<w:bdr w:val="single" w:sz="8" w:space="2" w:color="1F4E79"/>"#);
    let navy = Rgb {
        r: 0x1F,
        g: 0x4E,
        b: 0x79,
    };
    assert!(
        run_border_rects(&colored.list)
            .iter()
            .all(|r| r.color == navy)
    );
}

#[test]
fn inline_run_border_merges_matching_runs_splits_distinct_and_wraps_per_line() {
    let b1 = r#"<w:bdr w:val="single" w:sz="8" w:space="0" w:color="000000"/>"#;
    let b2 = r#"<w:bdr w:val="single" w:sz="8" w:space="0" w:color="FF0000"/>"#;
    let run = |rpr: &str, text: &str| {
        format!(r#"<w:r><w:rPr>{rpr}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    };
    let count_rects = |body: &str| {
        let target = crate::layout::testing::target_at(600, Clone::clone);
        let pass = pass_with(body, (NORMAL, Some(15)), None, Numbering::default(), target);
        pass.list.pages()[0]
            .items()
            .iter()
            .filter(|item| matches!(item, Item::Rect(_)))
            .count()
    };
    // Contiguous runs with identical `w:bdr` merge across bold/color changes into ONE 12-rect box.
    let merged = format!(
        "<w:p>{}{}</w:p>",
        run(b1, "Hello "),
        run(&format!("{b1}<w:b/><w:color w:val=\"FF0000\"/>"), "World")
    );
    assert_eq!(count_rects(&merged), 12);

    // Different `w:bdr` color splits into TWO 12-rect boxes (24 rects total).
    let split = format!("<w:p>{}{}</w:p>", run(b1, "Left"), run(b2, "Right"));
    assert_eq!(count_rects(&split), 24);

    // An unbordered space between matching bordered runs splits into TWO 12-rect boxes.
    let gapped = format!(
        "<w:p>{}{}{}</w:p>",
        run(b1, "Left"),
        run("", " "),
        run(b1, "Right")
    );
    assert_eq!(count_rects(&gapped), 24);

    // A narrow paragraph wrapping a single bordered run onto 2 lines draws 2 closed boxes (24 rects).
    let wrapped = format!(
        r#"<w:p><w:pPr><w:ind w:right="8200"/></w:pPr>{}</w:p>"#,
        run(b1, "Alpha beta gamma delta")
    );
    let target = crate::layout::testing::target_at(600, Clone::clone);
    let pass = pass_with(
        &wrapped,
        (NORMAL, Some(15)),
        None,
        Numbering::default(),
        target,
    );
    assert!(pass.lines.len() >= 2, "expected wrapped lines");
    let rect_count = pass.list.pages()[0]
        .items()
        .iter()
        .filter(|item| matches!(item, Item::Rect(_)))
        .count();
    assert_eq!(rect_count, pass.lines.len() * 12);
}

#[test]
fn inline_run_border_insets_shading_but_keeps_highlight_full_height_under_border() {
    use f_office_paint::Rgb;
    use f_office_units::Length;

    let bdr = r#"<w:bdr w:val="single" w:sz="8" w:space="2" w:color="000000"/>"#;
    let body = format!(
        concat!(
            r#"<w:p>"#,
            r#"<w:r><w:rPr>{bdr}<w:shd w:val="clear" w:color="auto" w:fill="FFFF00"/></w:rPr><w:t>Shd</w:t></w:r>"#,
            r#"<w:r><w:t xml:space="preserve"> </w:t></w:r>"#,
            r#"<w:r><w:rPr>{bdr}<w:highlight w:val="yellow"/></w:rPr><w:t>Hl</w:t></w:r>"#,
            r#"</w:p>"#,
        ),
        bdr = bdr
    );
    let target = crate::layout::testing::target_at(600, Clone::clone);
    let pass = pass_with(
        &body,
        (NORMAL, Some(15)),
        None,
        Numbering::default(),
        target,
    );
    let yellow = Rgb {
        r: 255,
        g: 255,
        b: 0,
    };
    let yellows: Vec<&f_office_paint::Rect> = pass.list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) if r.color == yellow => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(yellows.len(), 2);
    // Shading (`yellows[0]`) is inset by 2 * pad (2 * 24 dots = 48 dots = 5.76 pt) relative to
    // highlight (`yellows[1]`).
    let dot = Length::from_units(12 * Length::UNITS_PER_POINT / 100);
    assert_eq!(yellows[1].height - yellows[0].height, dot * 48);
    // Border rectangles paint AFTER both background fills (on top of shading and highlight).
    let last_yellow_idx = pass.list.pages()[0]
        .items()
        .iter()
        .rposition(|item| matches!(item, Item::Rect(r) if r.color == yellow))
        .unwrap();
    let last_black_idx = pass.list.pages()[0]
        .items()
        .iter()
        .rposition(|item| matches!(item, Item::Rect(r) if r.color == Rgb::BLACK))
        .unwrap();
    assert!(last_black_idx > last_yellow_idx);
}
