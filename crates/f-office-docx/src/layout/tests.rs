//! Tests of the line, paragraph and measuring rules of the layout.

use super::line::draw::{Drawn, drawn_x};
use super::line::height::{
    BoxTop, FromBottom, LineBox, SpaceBefore, Ties, below_text, boxed_baseline,
    holds_glyph_besides_white_space, line_box, placed_baseline, placed_baseline_and_form,
    text_baseline, text_below_object, text_end, twips_rest,
};
use super::line::shift::{
    AutoSpaceSpread, CenteredEnd, GapSpreadMode, MarkShrink, MarkSides, Shift, SpaceShares,
    aligned_as_last, centered_end_mode15, compressed_marks, compressed_marks_and_auto_space,
    distribute_gap_spread, east_asian_gap_spread, end_mark_blank, end_mark_share,
    inner_mark_shrink_before, inner_shrink_capacity, shift, spread_gap_in, spread_over_gaps,
    widen_end_mark_room,
};
use super::measure::{
    JUSTIFIED_SHRINK, WORD_PERFECT_SHRINK, balanced_spaces, balanced_spaces_with_fields,
    place_in_paragraph, shrink, spaces_beside_east_asian,
};
use super::paragraph::{Previous, gap, holds_glyph_besides_ascii_space};
use super::testing::plain_line_box;
use crate::grid::{DOT, base_device};
use crate::lines::{Line, Piece, Placed, Shrink};
use crate::mode::{CompatibilityMode, ModeRules};
use crate::props::{Alignment, LineSpacing, ListRef, ParaProps};
use crate::styles::Justification;
use crate::text::{FaceIndex, Glyph};
use f_office_units::Length;

#[test]
fn leaves_out_automatic_space_between_paragraphs_of_one_list() {
    let pt = |n: i64| Length::from_units(n * 25_400);
    // 5 pt written, 14 pt automatic, in list `list`.
    let auto = |list: Option<u32>| ParaProps {
        before: Some(pt(5)),
        after: Some(pt(5)),
        before_auto: Some(true),
        after_auto: Some(true),
        numbering: list.map(ListRef::of),
        ..ParaProps::default()
    };
    let gap_between = |a: Option<u32>, b: Option<u32>| {
        gap(Some(&Previous::of(&auto(a))), &auto(b)).units() / 25_400
    };
    assert_eq!(gap_between(Some(1), Some(1)), 0);
    assert_eq!(gap_between(Some(1), Some(2)), 14);
    assert_eq!(gap_between(None, Some(1)), 14);
    assert_eq!(gap_between(Some(1), None), 14);
    assert_eq!(gap_between(Some(0), Some(0)), 14);
    // Written space stays between items of one list.
    let written = ParaProps {
        after: Some(pt(5)),
        numbering: Some(ListRef::of(1)),
        ..ParaProps::default()
    };
    assert_eq!(
        gap(Some(&Previous::of(&written)), &written).units() / 25_400,
        5
    );
}

#[test]
fn adds_and_keeps_every_space_in_the_fixed_reading() {
    use crate::props::HtmlAutoSpacing;
    let pt = |n: i64| Length::from_units(n * 25_400);
    let fixed = |props: ParaProps| ParaProps {
        html_auto_spacing: Some(HtmlAutoSpacing::Fixed),
        ..props
    };
    let auto = |list: Option<u32>| {
        fixed(ParaProps {
            before_auto: Some(true),
            after_auto: Some(true),
            numbering: list.map(ListRef::of),
            ..ParaProps::default()
        })
    };
    let between = |a: &ParaProps, b: &ParaProps| gap(Some(&Previous::of(a)), b).units() / 25_400;
    // 5 pt after and 5 pt before add, also between two paragraphs of one list.
    assert_eq!(between(&auto(Some(1)), &auto(Some(1))), 10);
    assert_eq!(between(&auto(None), &auto(None)), 10);
    let none = fixed(ParaProps::default());
    assert_eq!(between(&auto(None), &none), 5);
    // Written and automatic spaces add too.
    let written = |before: i64, after: i64| {
        fixed(ParaProps {
            before: Some(pt(before)),
            after: Some(pt(after)),
            ..ParaProps::default()
        })
    };
    assert_eq!(between(&auto(None), &written(12, 0)), 17);
    assert_eq!(between(&written(0, 6), &written(6, 0)), 12);
}

#[test]
fn keeps_a_space_after_at_a_cell_end_where_the_paragraph_or_the_reading_says_so() {
    use crate::props::HtmlAutoSpacing;
    use crate::quirks::CellEndListSpace::{Dropped, Kept};
    let auto = |list: Option<u32>, reading: HtmlAutoSpacing| {
        Previous::of(&ParaProps {
            after_auto: Some(true),
            numbering: list.map(ListRef::of),
            html_auto_spacing: Some(reading),
            ..ParaProps::default()
        })
    };
    let quirks =
        |list_space| crate::layout::testing::on_base_with(|p| p.with_variant(list_space)).1;
    let (kept, dropped) = (&quirks(Kept), &quirks(Dropped));
    let item = auto(Some(1), HtmlAutoSpacing::Html);
    assert!(item.keeps_after_at_cell_end(kept));
    assert!(!item.keeps_after_at_cell_end(dropped));
    assert!(!auto(None, HtmlAutoSpacing::Html).keeps_after_at_cell_end(kept));
    assert!(auto(None, HtmlAutoSpacing::Fixed).keeps_after_at_cell_end(dropped));
    let written = Previous::of(&ParaProps {
        after: Length::from_twips(100),
        ..ParaProps::default()
    });
    assert!(written.keeps_after_at_cell_end(dropped));
}

#[test]
fn line_boxes() {
    // Whole device dots, so that the rounding of the text baseline changes nothing.
    let u = |n: i64| Length::from_units(n * DOT);
    let exact = |h: i64| LineSpacing::Exact(u(h));
    let at_least = |h: i64| LineSpacing::AtLeast(u(h));
    // An excess of 200 is an object 300 tall on a text line of 100: the spacing scales
    // only the text, and with automatic spacing, or a smaller minimum, the object's top is at
    // the line top and its bottom on the baseline. A larger minimum keeps the baseline one
    // descent above the bottom. An exact height puts the baseline four fifths of the way
    // down, whatever the font.
    // Below single spacing, the line loses height above and below the text in the ratio of
    // its ascent and descent.
    let cases = [
        (LineSpacing::Auto(240), 0, (100, 80)),
        (LineSpacing::Auto(360), 0, (150, 80)),
        (LineSpacing::Auto(180), 0, (75, 60)),
        (exact(60), 0, (60, 48)),
        (exact(150), 0, (150, 120)),
        (at_least(60), 0, (100, 80)),
        (at_least(130), 0, (130, 110)),
        (LineSpacing::Auto(240), 200, (300, 300)),
        (LineSpacing::Auto(360), 200, (350, 300)),
        (exact(60), 200, (60, 48)),
        (at_least(130), 200, (300, 300)),
        (at_least(400), 200, (400, 380)),
    ];
    for (rule, excess, (height, baseline)) in cases {
        assert_eq!(
            line_box(
                &base_device(),
                (u(80), u(20), Length::ZERO),
                rule,
                (u(excess), false)
            ),
            (u(height), u(baseline)),
            "{rule:?} {excess}"
        );
    }
}

#[test]
fn space_after_puts_a_single_line_s_baseline_at_its_rounded_ascent() {
    // Times New Roman 12 pt: the cut descent gives 46 units, and on the last line of a
    // paragraph with space after, the rounded ascent of 46.68 units gives 47. The height
    // stays the single line, and an at-least minimum below it does the same.
    let at_12_pt = |units: i64| Length::from_units(units * 304_800 / 2048);
    let dots = |n: i64| Length::from_units(n * DOT);
    let metrics = (at_12_pt(1912), at_12_pt(443), Length::ZERO);
    let single = LineSpacing::Auto(240);
    let low = LineSpacing::AtLeast(Length::from_units(330_200));
    let line = |rule, spaced| line_box(&base_device(), metrics, rule, (Length::ZERO, spaced));
    assert_eq!(line(single, false).1, dots(46));
    assert_eq!(line(single, true).1, dots(47));
    assert_eq!(line(low, true).1, dots(47));
    assert_eq!(line(single, true).0, line(single, false).0);
    // A line that rounds up takes the rounded ascent too: 43.0 units, not 52.7 less the
    // rounded descent of 10.
    let tenths = |t: i64| Length::from_units(t * DOT / 10);
    assert_eq!(
        text_baseline(&base_device(), (tenths(430), tenths(97)), 240, true),
        tenths(430)
    );
}

#[test]
fn multiple_spacing_leaves_the_rise_of_a_list_label_unscaled() {
    let u = |n: i64| Length::from_units(n * DOT);
    // Text of 80 + 20 with a label that rises 10 above it.
    let metrics = (u(90), u(20), u(10));
    let line = |metrics, rule| line_box(&base_device(), metrics, rule, (Length::ZERO, false));
    // 1.5 times the text's 100, and the 10 on top. The baseline is the label's ascent.
    assert_eq!(line(metrics, LineSpacing::Auto(360)), (u(160), u(90)));
    // Half of the text's 100 and the 10 on top: the baseline is the 10 and half the text's 80.
    assert_eq!(line(metrics, LineSpacing::Auto(120)), (u(60), u(50)));
    // With single spacing, the line is as tall as the label's ascent and the descent.
    assert_eq!(
        line(metrics, LineSpacing::Auto(240)).0,
        line((u(90), u(20), Length::ZERO), LineSpacing::Auto(240)).0
    );
}

#[test]
fn a_list_label_keeps_its_size_under_a_mark_with_rtl() {
    use super::testing::{LARGE_LABELS, find, lay_out_with_numbering, marked};
    let list = r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr>"#;
    let item = |mark: &str| marked(&format!("{list}<w:rPr>{mark}</w:rPr>"), "X");
    let numbering = format!(
        r#"<w:numbering xmlns:w="{}">{LARGE_LABELS}</w:numbering>"#,
        crate::ns::W
    );
    let at = |mark| {
        let list = lay_out_with_numbering(&item(mark), &numbering);
        (find(&list, '1'), find(&list, 'X'))
    };
    // The 20 pt label of the level, not the 10 pt complex script size of the mark, sets the
    // line's height.
    assert_eq!(at("<w:rtl/>"), at(""));
}

#[test]
fn the_list_label_of_a_right_to_left_paragraph_takes_the_complex_script_size() {
    use super::testing::{find, lay_out_with_numbering, marked};
    let abstract_num = |id: u32, half_points: u32| {
        format!(
            r#"<w:abstractNum w:abstractNumId="{id}"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1-"/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr><w:rPr><w:sz w:val="20"/><w:szCs w:val="{half_points}"/></w:rPr></w:lvl></w:abstractNum>"#
        )
    };
    let num = |id: u32| format!(r#"<w:num w:numId="{id}"><w:abstractNumId w:val="{id}"/></w:num>"#);
    let numbering = format!(
        r#"<w:numbering xmlns:w="{}">{}{}{}{}</w:numbering>"#,
        crate::ns::W,
        abstract_num(1, 40),
        abstract_num(2, 20),
        num(1),
        num(2),
    );
    let baseline = |list: u32, direction: &str| {
        let item = marked(
            &format!(
                r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="{list}"/></w:numPr>{direction}"#
            ),
            "X",
        );
        find(&lay_out_with_numbering(&item, &numbering), 'X').2
    };
    // The label of 10 pt, and 20 pt for complex script text, raises the line only in a
    // paragraph that is right to left.
    assert!(baseline(1, "<w:bidi/>") > baseline(1, ""));
    assert_eq!(baseline(1, ""), baseline(2, ""));
    assert_eq!(baseline(2, "<w:bidi/>"), baseline(2, ""));
}

#[test]
fn multiple_spacing_puts_the_baseline_the_rounded_descent_above_the_rounded_extra() {
    use crate::quirks::MultipleBaseline;
    let rounded_ascent = crate::grid::Device::per_inch(288).unwrap();
    let above_extra = crate::layout::testing::device_at(288, |p| {
        p.with_variant(MultipleBaseline::DescentAboveExtra)
    });
    let quarter = rounded_ascent.dots(1);
    let baseline = |device, metrics, n| {
        line_box(device, metrics, LineSpacing::Auto(n), (Length::ZERO, false)).1
    };
    // Arial at 11 pt, with a single line of 2,355 of 2,048 units and a descent of 434:
    // 10.318 pt above the baseline and 2.331 pt below it.
    let arial = (
        Length::from_units(262_074),
        Length::from_units(59_209),
        Length::ZERO,
    );
    // At 1.5 lines, the line of 18.973 pt rounds to 19 pt and its extra of 6.324 pt to
    // 6.25 pt, and the baseline sits the descent's 2.25 pt above them, at 10.5 pt, not at
    // the rounded ascent of 10.25 pt.
    assert_eq!(baseline(&above_extra, arial, 360), quarter * 42);
    assert_eq!(baseline(&rounded_ascent, arial, 360), quarter * 41);
    // At 1.15 lines, the extra of 1.897 pt rounds up to 2 pt, so the baseline stays at 10.25
    // pt.
    assert_eq!(baseline(&above_extra, arial, 276), quarter * 41);
    // The baseline sits no higher than the rounded ascent: 10.2 pt and 2.2 pt at 1.5 lines
    // give 18.5 pt less 6.25 pt and 2.25 pt, which is 10 pt, above the ascent's 10.25 pt.
    let pt = |hundredths: i64| Length::from_units(hundredths * 254);
    let low = (pt(1020), pt(220), Length::ZERO);
    assert_eq!(baseline(&above_extra, low, 360), quarter * 41);
    // Single spacing and spacing below it keep their rules.
    for n in [120, 240] {
        assert_eq!(
            baseline(&above_extra, arial, n),
            baseline(&rounded_ascent, arial, n),
            "{n}"
        );
    }
}

#[test]
fn a_held_box_puts_the_baseline_at_most_one_dot_below_its_ascent_part() {
    use super::testing::{pass_with, target_at};
    use crate::quirks::{MultipleBaseline, SpaceBeforeAscent};
    use f_office_paint::{Page, Painted};
    // The baseline of the glyph "X", which the line of the second paragraph holds.
    let baseline = |variant: MultipleBaseline, before: u32| {
        let target = target_at(600, |p| {
            p.with_variant(variant)
                .with_variant(SpaceBeforeAscent::RoundedApart)
        });
        let body = format!(
            r#"<w:p><w:r><w:t>A</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before="{before}" w:after="4" w:line="390" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:sz w:val="46"/></w:rPr><w:t>X</w:t></w:r></w:p>"#
        );
        let pass = pass_with(
            &body,
            ("", None),
            None,
            crate::numbering::Numbering::default(),
            target,
        );
        pass.list
            .pages()
            .iter()
            .flat_map(Page::painted)
            .find_map(|item| {
                let Painted::Glyphs(run) = item else {
                    return None;
                };
                run.glyphs
                    .iter()
                    .find(|glyph| run.glyph_text(glyph).is_some_and(|text| text == "X"))
                    .map(|glyph| glyph.y)
            })
            .expect("the glyph X")
    };
    let dot = crate::grid::Device::per_inch(600).unwrap().dots(1);
    // The fake face at 23 pt ascends 18.4 pt and descends 4.6 pt, a third of a dot past a dot
    // each; at 1.625 lines the 14.375 pt below the descent and the space after of 4 twips are
    // 0.458 dot past a dot, and the space before of 13 twips 0.417 dot. The parts add up to
    // 1.54 dots, so the box's rounded height puts the descent part two dots below the ascent
    // part, and the limit puts the baseline one dot below it.
    let held = baseline(MultipleBaseline::DescentAboveExtra, 13);
    let one_dot = baseline(MultipleBaseline::DescentAboveExtraOneDot, 13);
    assert_eq!(held - one_dot, dot);
    // A space before of 8 twips is a third of a dot past a dot: the parts add up to less than
    // a dot and a half, the descent part lies one dot below the ascent part, and the limit
    // moves nothing.
    assert_eq!(
        baseline(MultipleBaseline::DescentAboveExtra, 8),
        baseline(MultipleBaseline::DescentAboveExtraOneDot, 8)
    );
}

#[test]
fn rounds_drawn_advances_to_a_ten_thousandth_of_an_em() {
    // Arial's "H" advances 1479/2048 em, 220,117 units at 12 pt. Word's PDF draws the next
    // glyph 0.7222 em on, at 220,127 units.
    let pt12 = Length::from_half_points(24).unwrap();
    let u = Length::from_units;
    let h = Drawn {
        exact: Length::ZERO,
        at: Length::ZERO,
        advance: u(220_117),
        spacing: None,
    };
    let drawn_x = |previous, x, size| {
        drawn_x(
            &base_device(),
            previous,
            (u(x), Length::ZERO),
            (size, 2_048),
        )
        .at
        .units()
    };
    assert_eq!(drawn_x(Some(h), 220_117, pt12), 220_127);
    // Kerning moves the next glyph as it is.
    assert_eq!(drawn_x(Some(h), 219_117, pt12), 219_127);
    // The rounding adds up along a run: "e" advances 1139/2048 em, 169,515 units, and is
    // drawn 0.5562 em on, 169,530 units.
    let e = Drawn {
        exact: u(220_117),
        at: u(220_127),
        advance: u(169_515),
        spacing: None,
    };
    assert_eq!(drawn_x(Some(e), 389_632, pt12), 389_657);
    // The first glyph of a run keeps its exact place.
    assert_eq!(drawn_x(None, 5, pt12), 5);
}

#[test]
fn draws_a_size_off_the_grid_with_character_spacing_and_whole_corrections() {
    // Times New Roman Bold at 14 pt, drawn at 58 dots (13.92 pt), in one text object: "P"
    // (1251 of 2048 units) gives the object 3.4 thousandths of character spacing,
    // since 614.35 - 611 rounds to 3.4. "o" (1024 units, width 500) is 502.874 thousandths of
    // the drawn em, 502.9 rounded, so its correction is 3.4 - 2.9 = 0.5, rounded to 1: the
    // writer draws it 502.4 thousandths on, 0.0066 pt short of its exact advance.
    let pt14 = Length::from_half_points(28).unwrap();
    let device = base_device();
    let (u, zero) = (Length::from_units, Length::ZERO);
    let p_advance = (pt14 * 1_251).div_round(2_048);
    let first = drawn_x(&device, None, (zero, p_advance), (pt14, 2_048));
    assert_eq!((first.at, first.spacing), (zero, None));
    let second = drawn_x(&device, Some(first), (p_advance, zero), (pt14, 2_048));
    assert_eq!(second.spacing, Some(34));
    let o_advance = (pt14 * 1_024).div_toward_zero(2_048);
    let o = Drawn {
        exact: u(1_000_000),
        at: u(1_000_000),
        advance: o_advance,
        spacing: Some(34),
    };
    let next = drawn_x(
        &device,
        Some(o),
        (u(1_000_000) + o_advance, zero),
        (pt14, 2_048),
    );
    // 502.4 thousandths of 13.92 pt.
    assert_eq!(next.at - u(1_000_000), u(177_633));
    assert_eq!(next.spacing, Some(34));
    // Times New Roman's "s" at 11 pt, drawn at 46 dots (11.04 pt): 797 units are 387.75016
    // thousandths of the drawn em, which round to 387.8, so the spacing is -1.2 thousandths,
    // as Word writes it. The advance rounded to a unit of length, 108,731, would give -1.3.
    let pt11 = Length::from_half_points(22).unwrap();
    let s_advance = (pt11 * 797).div_round(2_048);
    let s = drawn_x(&device, None, (zero, s_advance), (pt11, 2_048));
    let t = drawn_x(&device, Some(s), (s_advance, zero), (pt11, 2_048));
    assert_eq!(t.spacing, Some(-12));
    // Kerning after the first glyph counts in its step and so in the object's spacing: with 40
    // units more, the step is 407.21 thousandths of the drawn em, 407.2 rounded, 18.2 more than
    // the width.
    let kern = (pt11 * 40).div_round(2_048);
    let kerned = drawn_x(&device, Some(s), (s_advance + kern, zero), (pt11, 2_048));
    assert_eq!(kerned.spacing, Some(182));
}

#[test]
fn text_baselines() {
    // Tenths of a device dot.
    let tenths = |t: i64| Length::from_units(t * DOT / 10);
    let text_baseline = |ascent, descent, lines, spaced| {
        text_baseline(&base_device(), (ascent, descent), lines, spaced)
    };
    // A single line of 52.7 units rounds up, so the baseline sits the descent of 9.7
    // units, rounded to 10, above the exact bottom.
    assert_eq!(
        text_baseline(tenths(430), tenths(97), 240, false),
        tenths(427)
    );
    // A single line of 57.4 units rounds down to 57, and the descent of 10.8 units is cut
    // to 51 twips (10.63 units), which round to 11. The rounded ascent would give 47.
    assert_eq!(
        text_baseline(tenths(466), tenths(108), 240, false),
        tenths(460)
    );
    // With other spacing, the ascent rounds, here from 43.0 and from 46.6 units.
    assert_eq!(
        text_baseline(tenths(430), tenths(97), 276, false),
        tenths(430)
    );
    assert_eq!(
        text_baseline(tenths(466), tenths(108), 360, false),
        tenths(470)
    );
    // A rounded-up ascent: 44.5 units go to 45.
    assert_eq!(
        text_baseline(tenths(445), tenths(80), 480, false),
        tenths(450)
    );
    // A single line of exactly 57 units does not round up. Its descent of 10.5 units is
    // cut to 50 twips (10.42 units), which round to 10, so the baseline sits at 47.
    assert_eq!(
        text_baseline(tenths(465), tenths(105), 240, false),
        tenths(470)
    );
}

#[test]
fn a_first_line_s_box_holds_its_space_before() {
    // Times New Roman 12 pt below 8 pt of space before (16.67 device dots), whose box
    // starts at 300.6 units. The box of 74.16 units rounds down to 74, so the baseline is
    // the box's rounded top of 301 plus 74 less the descent of 11: 364. The line alone
    // rounds its top of 317.27 to 317 and gives 317 + 57 - 11 = 363.
    let at_12_pt = |units: i64| Length::from_units(units * 304_800 / 2048);
    let dots = |n: i64| Length::from_units(n * DOT);
    let (ascent, descent) = (at_12_pt(1912), at_12_pt(443));
    let before = Length::from_units(101_600);
    let top = Length::from_units(1_832_458) + before;
    let boxed = |before| {
        boxed_baseline(
            &base_device(),
            (top, SpaceBefore::of(Length::ZERO, before)),
            (ascent, descent),
            Ties::AwayFromTop,
        )
    };
    assert_eq!(boxed(before), dots(364));
    assert_eq!(boxed(Length::ZERO), dots(363));
    // A line of single spacing takes the box, also in a table cell.
    let size = LineBox {
        single: Some((ascent, descent)),
        ..plain_line_box((ascent, descent), ascent + descent, dots(363) - top)
    };
    assert_eq!(
        placed_baseline(
            &base_device(),
            (top, SpaceBefore::of(Length::ZERO, before)),
            &size,
            (Ties::AwayFromTop, BoxTop::Lower),
            (0, None)
        ),
        dots(364)
    );
    // A box that rounds up keeps the exact bottom: with 3 pt (12.5 units) of space before,
    // the box is 69.99 units, and the baseline is the exact top plus 57.495 less 11 units.
    let three = Length::from_units(76_200);
    assert_eq!(
        boxed(three),
        base_device().snap(top + ascent + descent - dots(11))
    );
}

#[test]
fn names_the_form_that_placed_a_baseline() {
    use crate::layout::BaselineForm;
    // Times New Roman 12 pt, as in the tests of single and multiple spacing above.
    let at_12_pt = |units: i64| Length::from_units(units * 304_800 / 2048);
    let (ascent, descent) = (at_12_pt(1912), at_12_pt(443));
    let rounded_ascent = base_device().snap(ascent);
    let top = Length::from_units(1_832_458);
    let form = |space: SpaceBefore, size: &LineBox| {
        let rounding = (Ties::AwayFromTop, BoxTop::Lower);
        placed_baseline_and_form(&base_device(), (top, space), size, rounding, (0, None)).1
    };
    let single = LineBox {
        single: Some((ascent, descent)),
        ..plain_line_box((ascent, descent), ascent + descent, ascent)
    };
    // A single box of 3 pt of space before rounds up, one of 8 pt rounds down.
    let space = |units: i64| SpaceBefore::of(Length::ZERO, Length::from_units(units));
    assert_eq!(form(space(76_200), &single), BaselineForm::SingleBottom);
    assert_eq!(form(space(101_600), &single), BaselineForm::SingleTop);
    let multiple = |baseline: Length| LineBox {
        multiple: true,
        ..plain_line_box(
            (ascent, descent),
            ((ascent + descent) * 276).div_toward_zero(240),
            baseline,
        )
    };
    // Below space before, the top, the space and the ascent round each; without it, a
    // baseline whole dots below the top rounds with the top, and another one rounds once.
    let whole = multiple(rounded_ascent);
    assert_eq!(form(space(254_000), &whole), BaselineForm::SpaceAndAscent);
    assert_eq!(
        form(SpaceBefore::Absent, &whole),
        BaselineForm::WholeDotsBelowTop
    );
    let exact = multiple(ascent);
    assert_eq!(form(SpaceBefore::Absent, &exact), BaselineForm::Baseline);
}

#[test]
fn a_line_below_single_spacing_rounds_its_top_or_its_bottom_by_its_height() {
    use crate::layout::BaselineForm;
    use crate::quirks::LowMultipleBaseline;
    let device = |variant| crate::layout::testing::device_at(600, |p| p.with_variant(variant));
    // A dot of 600 per inch is 3,048 half-EMUs.
    let dot = device(LowMultipleBaseline::RoundedOnce).dots(1).units();
    let dots = |n: i64, units: i64| Length::from_units(n * dot + units);
    let place = |variant, top: Length, (height, baseline): (Length, Length)| {
        let size = LineBox {
            multiple: true,
            ..plain_line_box((dots(70, 0), dots(20, 0)), height, baseline)
        };
        let rounding = (Ties::AwayFromTop, BoxTop::Lower);
        let rests = (0, None);
        placed_baseline_and_form(
            &device(variant),
            (top, SpaceBefore::Absent),
            &size,
            rounding,
            rests,
        )
    };
    // A height 80.25 dots and a baseline 65.6 dots below a top at 100.3: the top rounds to 100,
    // and 65.6 less half of 0.25 rounds to 65. Rounded once, 165.9 gives 166.
    let low = (dots(80, 762), dots(65, 1829));
    let top = dots(100, 914);
    assert_eq!(
        place(LowMultipleBaseline::HeightFraction, top, low),
        (dots(165, 0), BaselineForm::HeightFraction)
    );
    assert_eq!(
        place(LowMultipleBaseline::RoundedOnce, top, low),
        (dots(166, 0), BaselineForm::Baseline)
    );
    // A height 80.7 dots and a baseline 65.3 dots below a top at 100.1: the bottom at 180.8
    // rounds to 181, and the baseline sits 15.4, rounded to 15, above it. Rounded once, 165.4
    // gives 165.
    let high = (dots(80, 2134), dots(65, 914));
    let top = dots(100, 305);
    assert_eq!(
        place(LowMultipleBaseline::HeightFraction, top, high).0,
        dots(166, 0)
    );
    assert_eq!(
        place(LowMultipleBaseline::RoundedOnce, top, high).0,
        dots(165, 0)
    );
}

#[test]
fn a_first_line_of_multiple_spacing_rounds_its_space_before_on_its_own() {
    // Times New Roman 12 pt at 1.15 lines below 10 pt of space before (41.67 device dots),
    // whose box starts at 300.6 units. The box's top rounds to 301 and the space to 42, so the
    // baseline lies the rounded ascent below 343. The exact top of 342.27 rounds to 342.
    let at_12_pt = |units: i64| Length::from_units(units * 304_800 / 2048);
    let dots = |n: i64| Length::from_units(n * DOT);
    let (ascent, descent) = (at_12_pt(1912), at_12_pt(443));
    let rounded_ascent = base_device().snap(ascent);
    let before = Length::from_units(254_000);
    let top = Length::from_units(1_832_458) + before;
    let size = |multiple| LineBox {
        multiple,
        ..plain_line_box(
            (ascent, descent),
            ((ascent + descent) * 276).div_toward_zero(240),
            rounded_ascent,
        )
    };
    let placed = |multiple| {
        placed_baseline(
            &base_device(),
            (top, SpaceBefore::of(Length::ZERO, before)),
            &size(multiple),
            (Ties::AwayFromTop, BoxTop::Lower),
            (0, None),
        )
    };
    // Outside tables and in a table cell alike.
    assert_eq!(placed(true), dots(343) + rounded_ascent);
    // Without space before, the exact top rounds as a whole.
    assert_eq!(placed(false), dots(342) + rounded_ascent);
    assert_eq!(
        placed_baseline(
            &base_device(),
            (top, SpaceBefore::Absent),
            &size(true),
            (Ties::AwayFromTop, BoxTop::Lower),
            (0, None)
        ),
        dots(342) + rounded_ascent
    );
}

#[test]
fn a_first_line_whose_descent_goes_above_the_extra_holds_its_space_before_in_its_box() {
    use crate::quirks::MultipleBaseline;
    let device = crate::layout::testing::device_at(600, |p| {
        p.with_variant(MultipleBaseline::DescentAboveExtra)
    });
    let dot = device.dots(1);
    // A line of 93.36 dots above and 21.63 below the baseline at 1.15 lines (132.24 dots),
    // below 4 pt (33.33 dots) of space before, whose box starts at 3,558.59 dots.
    let (ascent, descent) = (Length::from_units(284_561), Length::from_units(65_928));
    let height = Length::from_units(403_062);
    let before = Length::from_units(101_600);
    let top = Length::from_units(10_948_182);
    let size = LineBox {
        multiple: true,
        ..plain_line_box((ascent, descent), height, dot * 93)
    };
    // The box's top rounds to 3,559 dots. Its ascent of 126.69 dots rounds to 127, and so does
    // its height of 165.57 dots less the extra of 17.25 and the descent of 21.63, each rounded:
    // 166 - 17 - 22. The space rounded on its own (33) and the line's offset (93) give 126.
    let placed = |device| {
        placed_baseline(
            device,
            (top, SpaceBefore::of(Length::ZERO, before)),
            &size,
            (Ties::AwayFromTop, BoxTop::Lower),
            (0, None),
        )
    };
    assert_eq!(placed(&device), dot * (3559 + 127));
    let ascent_rule =
        crate::layout::testing::device_at(600, |p| p.with_variant(MultipleBaseline::RoundedAscent));
    assert_eq!(placed(&ascent_rule), dot * (3559 + 33 + 93));
    // Without space before, the line's own offset stays.
    assert_eq!(
        placed_baseline(
            &device,
            (top - before, SpaceBefore::Absent),
            &size,
            (Ties::AwayFromTop, BoxTop::Lower),
            (0, None)
        ),
        dot * (3559 + 93)
    );
}

#[test]
fn rounds_the_space_before_and_the_ascent_of_a_boxed_first_line_as_the_device_says() {
    use crate::quirks::{MultipleBaseline, SpaceBeforeAscent};
    let device = crate::layout::testing::device_at(600, |p| {
        p.with_variant(MultipleBaseline::DescentAboveExtra)
    });
    let dot = device.dots(1);
    // A single line of 93.36 dots above and 21.63 below the baseline, whose box holds 33.30
    // dots of space before and 10 dots of space after, and starts at 1,000 dots.
    let (ascent, descent) = (Length::from_units(284_561), Length::from_units(65_928));
    let before = Length::from_units(101_498);
    let size = LineBox {
        after: dot * 10,
        ..plain_line_box((ascent, descent), ascent + descent, dot * 93)
    };
    let placed = |variant| {
        placed_baseline(
            &crate::layout::testing::device_at(600, |p| {
                p.with_variant(MultipleBaseline::DescentAboveExtra)
                    .with_variant(variant)
            }),
            (dot * 1000 + before, SpaceBefore::of(Length::ZERO, before)),
            &size,
            (Ties::AwayFromTop, BoxTop::Lower),
            (0, None),
        )
    };
    // The descent part: the box of 158.29 dots rounds to 158, less the space after (10) and
    // the descent (22), 126. The space and the ascent rounded together give 127 (126.66), and
    // each rounded on its own 33 + 93 = 126.
    assert_eq!(placed(SpaceBeforeAscent::RoundedTogether), dot * 1127);
    assert_eq!(placed(SpaceBeforeAscent::RoundedApart), dot * 1126);
}

#[test]
fn the_top_of_a_box_that_holds_its_space_before_carries_the_twips_rest_above_that_space() {
    use crate::quirks::{MultipleBaseline, TwipLengthUnit};
    let device = crate::layout::testing::device_at(600, |p| {
        p.with_variant(MultipleBaseline::DescentAboveExtra)
            .with_variant(TwipLengthUnit::Nearest4096ths)
    });
    let dot = device.dots(1);
    // The box's top lies at 1,710 twips, 712.5 dots, a length of whole 4096ths of a point. The
    // space before of 98 twips rounds down in those parts, so the line's top below it has a
    // rest that would take the box's top on half a dot up the page.
    let twips = |twips| Length::from_twips(twips).unwrap();
    let before = twips(98);
    let top = twips(1710) + before;
    let rest = twips_rest(&device, top).unwrap();
    assert!(rest < 0);
    let (ascent, descent) = (Length::from_units(284_561), Length::from_units(65_928));
    let size = LineBox {
        after: dot * 10,
        ..plain_line_box((ascent, descent), ascent + descent, dot * 93)
    };
    let placed = |twips| {
        placed_baseline(
            &device,
            (top, SpaceBefore::of(Length::ZERO, before)),
            &size,
            (Ties::AwayFromTop, BoxTop::Lower),
            (0, twips),
        )
    };
    // The box's top takes the dot below the half, as it does without any rest.
    assert_eq!(placed(Some(rest)), placed(None));
}

#[test]
fn a_last_line_s_box_holds_its_space_after_at_and_above_single_spacing() {
    use crate::quirks::MultipleBaseline;
    let device = crate::layout::testing::device_at(600, |p| {
        p.with_variant(MultipleBaseline::DescentAboveExtra)
    });
    let dot = device.dots(1);
    // Arial 11 pt: an ascent of 85.98 dots and a descent of 19.43. At 1.15 lines, a line of
    // 121.22 dots and an extra of 15.81: its rounded height of 121 less 16 and 19 gives 86,
    // the rounded ascent.
    let at_11_pt = |units: i64| Length::from_units(units * 279_400 / 2048);
    let (ascent, descent) = (at_11_pt(1921), at_11_pt(434));
    let size = |height: Length, after| LineBox {
        multiple: height > ascent + descent,
        after,
        ..plain_line_box((ascent, descent), height, dot * 86)
    };
    let multiple = ((ascent + descent) * 276).div_round(240);
    let top = dot * 1000;
    let placed = |device, height, after| {
        placed_baseline(
            device,
            (top, SpaceBefore::Absent),
            &size(height, after),
            (Ties::AwayFromTop, BoxTop::Lower),
            (0, None),
        )
    };
    let ten_pt = Length::from_units(254_000);
    // With 10 pt (83.33 dots) of space after in the box, the box of 204.55 dots rounds to 205
    // and its extra of 99.14 dots to 99, so the baseline lies 205 - 99 - 19 = 87 dots below
    // the top.
    assert_eq!(placed(&device, multiple, ten_pt), dot * (1000 + 87));
    // Without a space after in the box, the line's own offset stays.
    assert_eq!(placed(&device, multiple, Length::ZERO), dot * (1000 + 86));
    // At single spacing, the box of 188.74 dots rounds to 189, less 83 and 19.
    let single = ascent + descent;
    assert_eq!(placed(&device, single, ten_pt), dot * (1000 + 87));
    // Under the rounded ascent, the box does not hold the space after.
    let ascent_rule =
        crate::layout::testing::device_at(600, |p| p.with_variant(MultipleBaseline::RoundedAscent));
    assert_eq!(placed(&ascent_rule, single, ten_pt), dot * (1000 + 86));
}

#[test]
fn a_box_that_holds_space_rounds_its_top_at_the_body_s_top_as_a_box_of_multiple_spacing() {
    use crate::quirks::{MultipleBaseline, TopHalves};
    let device = crate::layout::testing::device_at(600, |p| {
        p.with_variant(MultipleBaseline::DescentAboveExtra)
            .with_variant(TopHalves::FixedPoint)
    });
    let dot = device.dots(1);
    // Arial 11 pt, single spacing, whose box holds 1.5 pt (12.5 dots) of space after: its
    // ascent part (86) and its descent part (118 - 13 - 19) are both 86 dots.
    let at_11_pt = |units: i64| Length::from_units(units * 279_400 / 2048);
    let (ascent, descent) = (at_11_pt(1921), at_11_pt(434));
    let size = LineBox {
        after: Length::from_units(38_100),
        ..plain_line_box((ascent, descent), ascent + descent, dot * 86)
    };
    // The box starts at a top margin of 1,134 twips, 472.5 dots, which the fixed-point step
    // takes to dot 472.
    let top = Length::from_units(1134 * Length::UNITS_PER_TWIP);
    let placed = |box_top| {
        placed_baseline(
            &device,
            (top, SpaceBefore::Absent),
            &size,
            (Ties::AwayFromTop, box_top),
            (0, None),
        )
    };
    assert_eq!(placed(BoxTop::PageTop), dot * (472 + 86));
    // Below the body's top, the half goes down the page.
    assert_eq!(placed(BoxTop::Lower), dot * (473 + 86));
}

#[test]
fn the_fifth_of_an_exact_line_on_half_a_dot_rounds_as_a_top_on_half_a_dot() {
    use crate::quirks::TopHalves;
    let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
    let device = crate::grid::Device::per_inch(600).unwrap();
    let dot = device.dots(1);
    // An exact line of 19.5 pt (390 twips, 162.5 dots) whose baseline lies four fifths down:
    // its part below the baseline is 78 twips, 32.5 dots, 18 twips in 60.
    let size = LineBox {
        from_bottom: FromBottom::Exact,
        ..plain_line_box((dot * 130, dot * 33), twips(390), twips(312))
    };
    // Its top at 1,834 twips puts its exact bottom at 926.67 dots, which rounds to 927.
    let placed = |top_halves| {
        placed_baseline(
            &crate::layout::testing::device_at(600, |p| p.with_variant(top_halves)),
            (twips(1834), SpaceBefore::Absent),
            &size,
            (Ties::AwayFromTop, BoxTop::Lower),
            (0, None),
        )
    };
    // The half of the fifth up, 33 dots above the bottom.
    assert_eq!(placed(TopHalves::AwayFromTop), dot * (927 - 33));
    // The fixed-point dot of 78 twips, 32 dots above the bottom.
    assert_eq!(placed(TopHalves::FixedPoint), dot * (927 - 32));
}

#[test]
fn a_spaced_exact_line_rounds_its_top_and_its_height_on_their_own() {
    use crate::layout::BaselineForm;
    let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
    let device = crate::grid::Device::per_inch(600).unwrap();
    let dot = device.dots(1);
    // An exact line of 14 pt (280 twips, 116.67 dots) whose baseline lies four fifths down: its
    // part below the baseline is 56 twips, 23.33 dots, which rounds to 23.
    let size = |from_bottom| LineBox {
        from_bottom,
        ..plain_line_box((dot * 90, dot * 23), twips(280), twips(224))
    };
    // Its top at 100.6 dots puts its exact bottom at 217.27 dots, which rounds to 217; the top
    // rounds to 101 and the height to 117, whose sum is 218.
    let top = Length::from_units(dot.units() * 100 + 1829);
    let placed = |from_bottom| {
        placed_baseline_and_form(
            &device,
            (top, SpaceBefore::Absent),
            &size(from_bottom),
            (Ties::AwayFromTop, BoxTop::Lower),
            (0, None),
        )
    };
    assert_eq!(
        placed(FromBottom::Exact),
        (dot * (217 - 23), BaselineForm::Bottom)
    );
    assert_eq!(
        placed(FromBottom::ExactSpaced),
        (dot * (218 - 23), BaselineForm::SpacedBottom)
    );
}

#[test]
fn an_at_least_line_whose_box_rounds_down_takes_its_rounded_top_and_height() {
    // Arial 10 pt (descent 17.66 dots of 1/600 inch, which rounds to 18) at a minimum of 281
    // twips (117.08 dots), whose exact top lies at 1,000.45 dots.
    let device = crate::grid::Device::per_inch(600).unwrap();
    let dot = device.dots(1);
    let at_10_pt = |units: i64| Length::from_units(units * 254_000 / 2048);
    let (ascent, descent) = (at_10_pt(1921), at_10_pt(434));
    let size = |height: Length, least: bool| LineBox {
        from_bottom: if least {
            FromBottom::AtLeast
        } else {
            FromBottom::Exact
        },
        ..plain_line_box((ascent, descent), height, height - descent)
    };
    let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
    let top = Length::from_units(3_049_372);
    let placed = |(top, before): (Length, Length), size: &LineBox| {
        placed_baseline(
            &device,
            (top + before, SpaceBefore::of(Length::ZERO, before)),
            size,
            (Ties::AwayFromTop, BoxTop::Lower),
            (0, None),
        )
    };
    // The height rounds down to 117, so the bottom is the rounded top of 1,000 plus 117, and
    // the baseline lies 18 dots above it. The exact bottom of 1,117.53 would round to 1,118.
    assert_eq!(
        placed((top, Length::ZERO), &size(twips(281), true)),
        dot * (1000 + 117 - 18)
    );
    // A line of exact height keeps its exact bottom rounded.
    assert_eq!(
        placed((top, Length::ZERO), &size(twips(281), false)),
        dot * (1118 - 18)
    );
    // Below 53 twips (22.08 dots) of space before, the box of 139.17 dots rounds down: its
    // top of 1,000.45 dots rounds to 1,000, and 139 more less 18 give the baseline.
    assert_eq!(
        placed((top, twips(53)), &size(twips(281), true)),
        dot * (1000 + 139 - 18)
    );
    // A minimum of 283 twips (117.92 dots) rounds up, and the exact bottom rounded stays: from
    // a top at 1,000.55 dots, 1,118.47 rounds to 1,118, where the rounded top plus the rounded
    // height would give 1,119.
    assert_eq!(
        placed(
            (Length::from_units(3_049_676), Length::ZERO),
            &size(twips(283), true)
        ),
        dot * (1118 - 18)
    );
}

#[test]
fn a_header_line_halfway_between_two_device_dots_rounds_up_the_page() {
    // A header distance of 708 twips puts the header's first line at 147.5 device dots. A
    // line of multiple spacing has its baseline the rounded ascent below that top. In the body
    // the half rounds down the page, to 148 units; in a header up the page, to 147.
    let at_12_pt = |units: i64| Length::from_units(units * 304_800 / 2048);
    let dots = |n: i64| Length::from_units(n * DOT);
    let (ascent, descent) = (at_12_pt(1912), at_12_pt(443));
    let rounded_ascent = base_device().snap(ascent);
    let top = Length::from_units(708 * Length::UNITS_PER_TWIP);
    let size = LineBox {
        multiple: true,
        ..plain_line_box(
            (ascent, descent),
            ((ascent + descent) * 276).div_toward_zero(240),
            rounded_ascent,
        )
    };
    let placed = |ties| {
        placed_baseline(
            &base_device(),
            (top, SpaceBefore::Absent),
            &size,
            (ties, BoxTop::Lower),
            (0, None),
        )
    };
    assert_eq!(placed(Ties::AwayFromTop), dots(148) + rounded_ascent);
    assert_eq!(placed(Ties::TowardTop), dots(147) + rounded_ascent);
    // A single line whose height rounds down rounds its top: 147.5 to 147, plus 57 units of
    // height, less the 11 units of its descent.
    let single = |ties| {
        boxed_baseline(
            &base_device(),
            (top, SpaceBefore::Absent),
            (ascent, descent),
            ties,
        )
    };
    assert_eq!(single(Ties::TowardTop), dots(147 + 57 - 11));
    assert_eq!(single(Ties::AwayFromTop), dots(148 + 57 - 11));
    // A position off the half rounds the same way in both.
    let off = |ties| {
        let at = (top + Length::from_units(100), SpaceBefore::Absent);
        placed_baseline(&base_device(), at, &size, (ties, BoxTop::Lower), (0, None))
    };
    assert_eq!(off(Ties::TowardTop), off(Ties::AwayFromTop));
}

#[test]
fn single_baselines_of_fonts_at_12_pt() {
    // The `hhea` ascender plus line gap and the win descent, in 2048 units per em, at 12 pt.
    let at_12_pt = |units: i64| Length::from_units(units * 304_800 / 2048);
    let baseline = |ascent: i64, descent: i64| {
        text_baseline(
            &base_device(),
            (at_12_pt(ascent), at_12_pt(descent)),
            240,
            false,
        )
        .units()
            / DOT
    };
    // Times New Roman and Arial both have a line of 57.495 device dots, which rounds down.
    // Times New Roman's descent of 51.91 twips is cut to 51, 10.63 units, and rounds to 11.
    assert_eq!(baseline(1825 + 87, 443), 46);
    // Arial's descent of 50.86 twips is cut to 50, 10.42 units, and rounds to 10.
    assert_eq!(baseline(1854 + 67, 434), 47);
    // Calibri's line of 61.035 units rounds down too, and its descent goes to 13 units.
    assert_eq!(baseline(1950, 550), 48);
}

#[test]
fn centered_single_lines_sit_in_the_middle_of_their_rounded_height() {
    use crate::quirks::SingleBaseline;
    let device =
        crate::layout::testing::device_at(288, |p| p.with_variant(SingleBaseline::Centered));
    // The `hhea` ascender plus line gap and the win descent, in 2048 units per em, at `hp`
    // half-points, and the baseline in dots of 0.25 pt.
    let baseline = |hp: i64, ascent: i64, descent: i64| {
        let at = |units: i64| Length::from_units(units * hp * 12_700 / 2048);
        text_baseline(&device, (at(ascent), at(descent)), 240, false).units()
            / device.dots(1).units()
    };
    // Arial 9 pt: a line of 41.40 dots rounds to 41 and loses 0.40, and the ascent of 33.77
    // dots less 0.20 rounds to 34, one dot below the rounded height less the rounded descent.
    assert_eq!(baseline(18, 1854 + 67, 434), 34);
    // Times New Roman 9 pt has the same line, but an ascent of 33.61 dots: 33.41 rounds to 33.
    assert_eq!(baseline(18, 1825 + 87, 443), 33);
    // Calibri 8 pt: 39.06 dots round to 39, and the ascent of 30.47 less 0.03 rounds to 30,
    // where the descent of 8.59 dots, cut to whole twips (8.4 dots), would leave 31.
    assert_eq!(baseline(16, 1950, 550), 30);
}

#[test]
fn a_rounded_descent_puts_a_line_below_space_the_exact_descent_rounded_above_its_rounded_bottom() {
    use crate::quirks::SingleBaseline;
    let device = |variant| crate::layout::testing::device_at(600, |p| p.with_variant(variant));
    let dot = device(SingleBaseline::RoundedDescentBelowSpace).dots(1);
    // A line of 93.36 dots above and 21.63 below the baseline below 4 pt (33.33 dots) of space
    // before, whose box starts at 3,558.59 dots: the box of 148.32 dots rounds down to 148.
    let (ascent, descent) = (Length::from_units(284_561), Length::from_units(65_928));
    let before = Length::from_units(101_600);
    let top = Length::from_units(10_846_582) + before;
    let placed = |variant| {
        boxed_baseline(
            &device(variant),
            (top, SpaceBefore::of(Length::ZERO, before)),
            (ascent, descent),
            Ties::AwayFromTop,
        )
    };
    // The box's top rounds to 3,559 dots. The exact descent rounds to 22, so the baseline sits
    // 148 - 22 dots below it; the descent cut to 51 twips (21.25 dots) rounds to 21.
    assert_eq!(
        placed(SingleBaseline::RoundedDescentBelowSpace),
        dot * (3559 + 126)
    );
    assert_eq!(placed(SingleBaseline::CutDescent), dot * (3559 + 127));
    // The middle of the box, 126.69 dots less half of the 0.32 that it loses, rounds to 127.
    assert_eq!(placed(SingleBaseline::Centered), dot * (3559 + 127));
}

#[test]
fn a_rounded_descent_below_space_holds_where_a_new_page_left_the_space_out() {
    use crate::quirks::SingleBaseline;
    let device = crate::layout::testing::device_at(600, |p| {
        p.with_variant(SingleBaseline::RoundedDescentBelowSpace)
    });
    let dot = device.dots(1);
    // A line of 93.60 dots above and 21.55 below the baseline: its height of 115.15 dots rounds
    // down to 115, its exact descent rounds to 22, and its middle, 93.60 less half of the 0.15
    // that the height loses, rounds to 94.
    let (ascent, descent) = (Length::from_units(285_293), Length::from_units(65_684));
    let top = dot * 1000;
    let placed =
        |top, space| boxed_baseline(&device, (top, space), (ascent, descent), Ties::AwayFromTop);
    // The first line of a paragraph whose space before a new page left out: 115 - 22.
    let dropped = SpaceBefore::of(dot * 50, Length::ZERO);
    assert_eq!(dropped, SpaceBefore::Dropped(dot * 50));
    assert_eq!(placed(top, dropped), dot * (1000 + 93));
    // A later line, or a line of a paragraph without space before, takes the centered form.
    let absent = SpaceBefore::of(Length::ZERO, Length::ZERO);
    assert_eq!(absent, SpaceBefore::Absent);
    assert_eq!(placed(top, absent), dot * (1000 + 94));
    // Below 6 pt (50 dots) of space before, the box of 165.15 dots rounds down to 165.
    let before = dot * 50;
    assert_eq!(SpaceBefore::of(before, before), SpaceBefore::Held(before));
    assert_eq!(
        placed(top + before, SpaceBefore::Held(before)),
        dot * (1000 + 165 - 22)
    );
}

#[test]
fn an_exact_line_whose_box_rounds_down_takes_the_forms_of_a_single_line_under_box_forms() {
    use crate::quirks::{ExactBaseline, SingleBaseline};
    let device = |variant| {
        crate::layout::testing::device_at(600, |p| {
            p.with_variant(SingleBaseline::RoundedDescentBelowSpace)
                .with_variant(variant)
        })
    };
    let dot = device(ExactBaseline::BoxForms).dots(1);
    let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
    let exact = |height: Length| {
        let baseline = (height * 4).div_round(5);
        LineBox {
            from_bottom: FromBottom::Exact,
            ..plain_line_box((baseline, height - baseline), height, baseline)
        }
    };
    let placed = |variant, top, space, height| {
        placed_baseline(
            &device(variant),
            (top, space),
            &exact(height),
            (Ties::AwayFromTop, BoxTop::Lower),
            (0, None),
        )
    };
    // A later line of 301 twips (125.42 dots) whose exact top lies 0.125 dots below dot 1,000.
    // Its baseline lies 100.33 dots down and 25.08 dots above the bottom. The rounded exact
    // bottom of 1,125.54 dots gives 1,126 - 25. The box rounds down to 125 dots, and the
    // centered form gives 100.33 less half of 0.42, rounded: 100 below dot 1,000.
    let top = dot * 1000 + Length::from_units(381);
    let later = |variant| placed(variant, top, SpaceBefore::Absent, twips(301));
    assert_eq!(later(ExactBaseline::RoundedBottom), dot * 1101);
    assert_eq!(later(ExactBaseline::BoxForms), dot * 1100);
    // A first line of 259 twips below 80 twips of space before, a box of 339 twips (141.25
    // dots) whose top lies 0.375 dots below dot 1,000. The descent of 21.58 dots rounds to 22,
    // and the rounded descent gives 141 - 22, where the rounded exact bottom gives 120 and the
    // centered form 120 as well.
    let before = twips(80);
    let first = |variant| {
        placed(
            variant,
            dot * 1000 + Length::from_units(1143) + before,
            SpaceBefore::of(before, before),
            twips(259),
        )
    };
    assert_eq!(first(ExactBaseline::RoundedBottom), dot * 1120);
    assert_eq!(first(ExactBaseline::BoxForms), dot * 1119);
    // A box that rounds up keeps the rounded exact bottom: 302 twips are 125.83 dots.
    let up = |variant| placed(variant, top, SpaceBefore::Absent, twips(302));
    assert_eq!(
        up(ExactBaseline::BoxForms),
        up(ExactBaseline::RoundedBottom)
    );
    // A box on exactly half a dot keeps it too: 306 twips are 127.5 dots. Below a top 0.6 dot
    // past a whole dot, the centered form would put the baseline one dot lower.
    let half = |variant| {
        placed(
            variant,
            dot * 1000 + Length::from_units(1829),
            SpaceBefore::Absent,
            twips(306),
        )
    };
    assert_eq!(half(ExactBaseline::RoundedBottom), dot * 1102);
    assert_eq!(half(ExactBaseline::BoxForms), dot * 1102);
}

#[test]
fn an_exact_line_between_two_border_rooms_sits_in_the_middle_of_the_room_between_their_dots() {
    let device = crate::layout::testing::device_at(600, Clone::clone);
    let dot = device.dots(1);
    let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
    // Rooms of 5 and 30 twips (2 1/12 and 12 1/2 dots) round to 2 and 13 dots, and the box of
    // 365 twips (152 1/12 dots) to 152, so the line of 330 twips (137 1/2 dots) keeps 137 dots.
    // Its baseline 110 dots down moves up a quarter dot and rounds up to 110, below the 2 dots
    // of the top room.
    let offset = device.centred_room_baseline((twips(5), twips(30)), (twips(330), twips(264)));
    assert_eq!(offset, dot * 112);
}

#[test]
fn an_at_least_line_below_a_border_room_takes_the_room_as_its_rounded_bottom_less_the_line() {
    use crate::quirks::SpaceBeforeAscent;
    let device =
        crate::layout::testing::device_at(600, |p| p.with_variant(SpaceBeforeAscent::RoundedApart));
    let dot = device.dots(1);
    let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
    let (ascent, descent, height) = (twips(214), twips(52), twips(280));
    let (before, after) = (twips(30), twips(5));
    let size = LineBox {
        from_bottom: FromBottom::AtLeast,
        after,
        top_room: before,
        ..plain_line_box((ascent, descent), height, height - descent)
    };
    let baseline = |size: &LineBox| {
        placed_baseline(
            &device,
            (dot * 1000 + before, SpaceBefore::of(before, before)),
            size,
            (Ties::AwayFromTop, BoxTop::Lower),
            (0, None),
        )
    };
    // The top room of 12 1/2 dots and the line of 116 2/3 round together to 129, less the line's
    // 117: 12 dots, above the extra of 5 5/6 dots and the ascent of 89 1/6, rounded to 6 and 89.
    // The descent side, 131 less the bottom room's 2 and the descent's 22, is 107 too.
    assert_eq!(baseline(&size), dot * (1000 + 12 + 6 + 89));
    // A space before of the same length, without a border's room, rounds on its own to 13.
    let spaced = LineBox {
        top_room: Length::ZERO,
        ..size
    };
    assert_eq!(baseline(&spaced), dot * (1000 + 13 + 6 + 89));
}

#[test]
fn a_low_line_between_border_rooms_takes_the_lower_of_its_rounded_top_and_bottom_sides() {
    let device = crate::layout::testing::device_at(600, crate::profile::Profile::clone);
    let dot = device.dots(1);
    let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
    let (ascent, descent, height, offset) = (twips(224), twips(52), twips(248), twips(202));
    let room = twips(25);
    let size = LineBox {
        multiple: true,
        after: room,
        top_room: room,
        ..plain_line_box((ascent, descent), height, offset)
    };
    let baseline = placed_baseline(
        &device,
        (dot * 1000 + room, SpaceBefore::of(room, room)),
        &size,
        (Ties::AwayFromTop, BoxTop::Lower),
        (0, None),
    );
    // Rooms of 10 5/12 dots round to 10 each, the line of 103 1/3 dots and its offset of 84 1/6
    // to 103 and 84. Below the top: 10 and 84, 94 dots. Above the box's bottom of 124 1/6 dots,
    // rounded to 124: the bottom room's 10 and the 19 of the line below the baseline, 95 dots.
    assert_eq!(baseline, dot * (1000 + 95));
}

#[test]
fn a_low_line_below_a_top_border_room_alone_takes_the_higher_of_its_two_rounded_bottoms() {
    let device = crate::layout::testing::device_at(600, crate::profile::Profile::clone);
    let dot = device.dots(1);
    let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
    let (ascent, descent, height, offset) = (twips(224), twips(52), twips(248), twips(202));
    let room = twips(12);
    let size = LineBox {
        multiple: true,
        top_room: room,
        ..plain_line_box((ascent, descent), height, offset)
    };
    let baseline = placed_baseline(
        &device,
        (dot * 1000 + twips(1) + room, SpaceBefore::of(room, room)),
        &size,
        (Ties::AwayFromTop, BoxTop::Lower),
        (0, None),
    );
    // The box's top of 1000 5/12 dots, its room of 5 and its line of 103 1/3 end at 1108 3/4,
    // rounded to 1109; its top rounded to 1000 and its room and line rounded to 108 end at 1108,
    // the higher one. The 19 1/6 dots of the line below the baseline round to 19.
    assert_eq!(baseline, dot * (1108 - 19));
}

#[test]
fn an_exact_box_that_rounds_down_on_entered_lengths_takes_its_shorter_dot_and_the_entered_fifth() {
    use crate::quirks::{
        ExactBaseline, ExactBoxLength, ExactFifthHalves, SingleBaseline, TwipLengthUnit,
    };
    let device = |length| {
        crate::layout::testing::device_at(600, |p| {
            p.with_variant(SingleBaseline::RoundedDescentBelowSpace)
                .with_variant(ExactBaseline::BoxForms)
                .with_variant(TwipLengthUnit::Nearest4096ths)
                .with_variant(ExactFifthHalves::Entered)
                .with_variant(length)
        })
    };
    let dot = device(ExactBoxLength::Exact).dots(1);
    let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
    // The first line of a paragraph below `before` twips of space before, of an exact height
    // of `height` twips, whose box's top lies on dot 1,000.
    let placed = |length, before: i64, height: i64| {
        let device = device(length);
        let (before, height) = (twips(before), twips(height));
        let baseline = (height * 4).div_round(5);
        let size = LineBox {
            from_bottom: FromBottom::Exact,
            twips: twips_rest(&device, height),
            ..plain_line_box((baseline, height - baseline), height, baseline)
        };
        placed_baseline(
            &device,
            (dot * 1000 + before, SpaceBefore::of(before, before)),
            &size,
            (Ties::AwayFromTop, BoxTop::Lower),
            (0, None),
        )
    };
    // 30 twips above 204: a box of 234 twips, 97.5 dots, whose entries sum 0.2 part below it,
    // so it rounds down to 97 dots. The fifth of 40.8 twips is 17 dots. On the exact length the
    // box rounds up, and its bottom of 1,097.5 dots goes to 1,098.
    assert_eq!(
        placed(ExactBoxLength::Entered, 30, 204),
        dot * (1000 + 97 - 17)
    );
    assert_eq!(placed(ExactBoxLength::Exact, 30, 204), dot * (1098 - 17));
    // 24 twips above 150: a box of 174 twips, 72.5 dots, whose space before enters 0.2 part
    // below it. The fifth of 30 twips, 12.5 dots, is 6,144 whole parts, exactly on the half, so
    // it takes the longer dot, 13, above the shorter box.
    assert_eq!(
        placed(ExactBoxLength::Entered, 24, 150),
        dot * (1000 + 72 - 13)
    );
    assert_eq!(placed(ExactBoxLength::Exact, 24, 150), dot * (1073 - 13));
    // 7 twips above 210: a box of 217 twips, 90.42 dots, rounds down by its exact length. The
    // fifth of 42 twips is 17.5 dots, and 8,601 whole parts of the entered height, below the
    // half, so under entered lengths it takes the shorter dot, 17, where the box forms of a
    // single line take the longer one, 18.
    assert_eq!(
        placed(ExactBoxLength::Entered, 7, 210),
        dot * (1000 + 90 - 17)
    );
    assert_eq!(
        placed(ExactBoxLength::Exact, 7, 210),
        dot * (1000 + 90 - 18)
    );
}

#[test]
fn the_fifth_of_an_exact_line_on_half_a_dot_takes_the_dot_of_its_entered_parts_under_entered() {
    use crate::quirks::{ExactBoxLength, ExactFifthHalves, TopHalves, TwipLengthUnit};
    let device = |halves| {
        crate::layout::testing::device_at(600, |p| {
            p.with_variant(TopHalves::FixedPoint)
                .with_variant(TwipLengthUnit::Nearest4096ths)
                .with_variant(ExactBoxLength::Entered)
                .with_variant(halves)
        })
    };
    let dot = device(ExactFifthHalves::AsTops).dots(1);
    let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
    // A later line of an exact height of `height` twips whose top lies on dot 1,000.
    let placed = |halves, height: i64| {
        let device = device(halves);
        let height = twips(height);
        let baseline = (height * 4).div_round(5);
        let size = LineBox {
            from_bottom: FromBottom::Exact,
            twips: twips_rest(&device, height),
            ..plain_line_box((baseline, height - baseline), height, baseline)
        };
        placed_baseline(
            &device,
            (dot * 1000, SpaceBefore::Absent),
            &size,
            (Ties::AwayFromTop, BoxTop::Lower),
            (0, None),
        )
    };
    // 10.5 pt, 210 twips, 87.5 dots: the bottom of 1,087.5 dots goes to 1,088. The fifth of 42
    // twips, 17.5 dots, is 8,601.6 parts, and its 8,601 whole parts lie below the half, so it
    // takes 17 dots, where its fixed-point value takes 18.
    assert_eq!(placed(ExactFifthHalves::Entered, 210), dot * (1088 - 17));
    assert_eq!(placed(ExactFifthHalves::AsTops, 210), dot * (1088 - 18));
    // 7.5 pt, 150 twips, 62.5 dots: the fifth of 30 twips, 12.5 dots, is 6,144 whole parts,
    // exactly on the half, so it takes the longer dot, 13, under both.
    assert_eq!(placed(ExactFifthHalves::Entered, 150), dot * (1063 - 13));
    assert_eq!(placed(ExactFifthHalves::AsTops, 150), dot * (1063 - 13));
}

#[test]
fn a_single_line_top_on_half_a_dot_takes_the_dot_of_its_top_halves() {
    use crate::quirks::{SingleBaseline, TopHalves};
    let device = |variant| {
        crate::layout::testing::device_at(600, |p| {
            p.with_variant(SingleBaseline::RoundedDescentBelowSpace)
                .with_variant(variant)
        })
    };
    let dot = device(TopHalves::AwayFromTop).dots(1);
    // The line of 93.36 dots above and 21.63 below the baseline below 4 pt of space before,
    // whose box of 148.32 dots rounds down, with the box's top at a top margin of 2 cm: 1,134
    // twips, 472.5 dots, 54 in 60 twips.
    let (ascent, descent) = (Length::from_units(284_561), Length::from_units(65_928));
    let before = Length::from_units(101_600);
    let top = Length::from_units(1_134 * Length::UNITS_PER_TWIP) + before;
    let placed = |variant, ties| {
        boxed_baseline(
            &device(variant),
            (top, SpaceBefore::of(Length::ZERO, before)),
            (ascent, descent),
            ties,
        )
    };
    // In the body the fixed-point step sends the half up the page, to dot 472; the plain half
    // up gives 473. The baseline sits 148 - 22 dots below.
    assert_eq!(
        placed(TopHalves::FixedPoint, Ties::AwayFromTop),
        dot * (472 + 126)
    );
    assert_eq!(
        placed(TopHalves::AwayFromTop, Ties::AwayFromTop),
        dot * (473 + 126)
    );
    // A turned cell's frame takes no rule of whole twips: the half goes down the frame.
    assert_eq!(
        placed(TopHalves::FixedPoint, Ties::TurnedFrame),
        dot * (473 + 126)
    );
    // A header keeps its own rule, a half up the page, with either variant.
    assert_eq!(
        placed(TopHalves::FixedPoint, Ties::TowardTop),
        dot * (472 + 126)
    );
    assert_eq!(
        placed(TopHalves::AwayFromTop, Ties::TowardTop),
        dot * (472 + 126)
    );
    // A box whose height rounds up keeps its rule: without the space before, the line of
    // 114.99 dots rounds up, and its baseline sits the rounded descent above its exact bottom.
    let bare = |variant| {
        boxed_baseline(
            &device(variant),
            (top - before, SpaceBefore::Absent),
            (ascent, descent),
            Ties::AwayFromTop,
        )
    };
    assert_eq!(bare(TopHalves::FixedPoint), bare(TopHalves::AwayFromTop));
}

#[test]
fn a_single_line_top_in_a_cell_takes_the_dot_of_its_place_and_not_of_the_twips_rest() {
    use crate::quirks::TopHalves;
    let device = crate::layout::testing::device_at(600, |p| p.with_variant(TopHalves::FixedPoint));
    let dot = device.dots(1);
    // A single line whose box of 115.01 dots rounds down, at 2,478 twips, exactly on half a
    // dot (1,032.5 dots). As one length in 1/65,536 pt, the place lies short of the half and
    // takes dot 1,032; a twips rest of entered lengths above it that lies past it sends the
    // body's line to dot 1,033.
    let (ascent, descent) = (Length::from_units(284_561), Length::from_units(66_000));
    let size = LineBox {
        single: Some((ascent, descent)),
        ..plain_line_box((ascent, descent), ascent + descent, ascent)
    };
    let top = Length::from_units(2_478 * Length::UNITS_PER_TWIP);
    let placed = |ties| {
        let at = (top, SpaceBefore::Absent);
        placed_baseline_and_form(&device, at, &size, (ties, BoxTop::Lower), (0, Some(1_905)))
    };
    let (body, form) = placed(Ties::AwayFromTop);
    let (cell, _) = placed(Ties::Cell);
    assert_eq!(form, crate::layout::BaselineForm::SingleTop);
    assert_eq!(body - cell, dot);
    // A height rest still decides the half in a cell.
    let rested = placed_baseline_and_form(
        &device,
        (top, SpaceBefore::Absent),
        &size,
        (Ties::Cell, BoxTop::Lower),
        (1, Some(-1_270)),
    );
    assert_eq!(rested.0, body);
}

/// The baseline of a line of multiple spacing whose box has the top `at`, with the baseline
/// `baseline` below its top, on a device of 600 dots per inch with the line top's half
/// `variant`, in the body.
fn multiple_at(
    variant: crate::quirks::TopHalves,
    at: (Length, SpaceBefore),
    baseline: Length,
    box_top: BoxTop,
) -> Length {
    let device = crate::layout::testing::device_at(600, |p| p.with_variant(variant));
    let dot = device.dots(1);
    let line = LineBox {
        multiple: true,
        ..plain_line_box((dot * 14, dot * 4), dot * 21, baseline)
    };
    placed_baseline(&device, at, &line, (Ties::AwayFromTop, box_top), (0, None))
}

#[test]
fn a_multiple_line_at_the_page_top_on_half_a_dot_takes_the_dot_of_its_top_halves() {
    use crate::quirks::TopHalves;
    let dot = crate::grid::Device::per_inch(600).unwrap().dots(1);
    let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
    // A top margin of 2 cm, 1,134 twips, 472.5 dots, 54 in 60 twips: at the body's top on a
    // page the fixed-point step sends the half up the page, to dot 472; below it, and with the
    // plain half up, the top goes to dot 473. The baseline lies 15 dots below the top.
    let margin = (twips(1_134), SpaceBefore::Absent);
    let at = |variant, box_top| multiple_at(variant, margin, dot * 15, box_top);
    assert_eq!(at(TopHalves::FixedPoint, BoxTop::PageTop), dot * (472 + 15));
    assert_eq!(at(TopHalves::FixedPoint, BoxTop::Lower), dot * (473 + 15));
    assert_eq!(
        at(TopHalves::AwayFromTop, BoxTop::PageTop),
        dot * (473 + 15)
    );
    // The box's top below 6 pt (50 dots) of space before that a page break kept.
    let before = twips(120);
    let spaced = (twips(1_134) + before, SpaceBefore::of(before, before));
    let below = |box_top| multiple_at(TopHalves::FixedPoint, spaced, dot * 15, box_top);
    assert_eq!(below(BoxTop::PageTop), dot * (472 + 50 + 15));
    assert_eq!(below(BoxTop::Lower), dot * (473 + 50 + 15));
}

#[test]
fn a_multiple_line_at_the_page_top_keeps_the_half_up_off_the_fixed_point_halves() {
    use crate::quirks::TopHalves::FixedPoint;
    let dot = crate::grid::Device::per_inch(600).unwrap().dots(1);
    let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
    // A top margin of 1,170 twips, 30 in 60, lies on the fixed-point grid: the higher dot.
    let thirty = (twips(1_170), SpaceBefore::Absent);
    assert_eq!(
        multiple_at(FixedPoint, thirty, dot * 15, BoxTop::PageTop),
        dot * (488 + 15)
    );
    // A baseline off the dot grid, as below single spacing, rounds with the top as before.
    let margin = (twips(1_134), SpaceBefore::Absent);
    let off = dot * 15 + Length::from_units(1_000);
    assert_eq!(
        multiple_at(FixedPoint, margin, off, BoxTop::PageTop),
        multiple_at(FixedPoint, margin, off, BoxTop::Lower)
    );
}

#[test]
fn a_box_that_holds_its_space_after_at_the_page_top_on_half_a_dot_takes_the_fixed_point_dot() {
    use crate::quirks::{MultipleBaseline, TopHalves};
    let device = |variant| {
        crate::layout::testing::device_at(600, |p| {
            p.with_variant(MultipleBaseline::DescentAboveExtra)
                .with_variant(variant)
        })
    };
    let dot = device(TopHalves::AwayFromTop).dots(1);
    let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
    // Arial 11 pt at single spacing with 10 pt of space after in its box lies 87 dots below
    // the box's top (`a_last_line_s_box_holds_its_space_after_at_and_above_single_spacing`).
    // At a top margin of 1,134 twips, 472.5 dots, the box's top at the body's top on a page
    // takes the fixed-point dot 472, as the other boxes there do; below it, and with the plain
    // half up, 473.
    let at_11_pt = |units: i64| Length::from_units(units * 279_400 / 2048);
    let (ascent, descent) = (at_11_pt(1921), at_11_pt(434));
    let line = LineBox {
        after: Length::from_units(254_000),
        ..plain_line_box((ascent, descent), ascent + descent, dot * 86)
    };
    let placed = |variant, box_top| {
        placed_baseline(
            &device(variant),
            (twips(1_134), SpaceBefore::Absent),
            &line,
            (Ties::AwayFromTop, box_top),
            (0, None),
        )
    };
    assert_eq!(
        placed(TopHalves::FixedPoint, BoxTop::PageTop),
        dot * (472 + 87)
    );
    assert_eq!(
        placed(TopHalves::FixedPoint, BoxTop::Lower),
        dot * (473 + 87)
    );
    assert_eq!(
        placed(TopHalves::AwayFromTop, BoxTop::PageTop),
        dot * (473 + 87)
    );
}

#[test]
fn a_space_before_that_a_natural_break_dropped_stays_in_the_box_above_the_page_top() {
    use crate::quirks::{DroppedSpaceBox, SingleBaseline};
    let device = |variant| {
        crate::layout::testing::device_at(600, |p| {
            p.with_variant(SingleBaseline::RoundedDescentBelowSpace)
                .with_variant(variant)
        })
    };
    let dot = device(DroppedSpaceBox::LeftOut).dots(1);
    // A line of single spacing of 95.8 dots, 18 of them below its baseline, whose paragraph's
    // 2 pt (16.67 dots) of space before a natural break dropped, at the body's top of 990 dots.
    // Its height rounds up, so without the space its baseline is the rounded descent above its
    // exact bottom: 990 + 95.8 - 18 = 1,067.8, dot 1,068. With the space above the page's top,
    // the box of 112.47 dots rounds down below its top at 973.33, dot 973: 973 + 112 - 18 =
    // 1,067, Word's dot.
    let (ascent, descent) = (Length::from_units(237_134), dot * 18);
    let line = LineBox {
        single: Some((ascent, descent)),
        ..plain_line_box((ascent, descent), ascent + descent, ascent)
    };
    let dropped = SpaceBefore::of(Length::from_units(50_800), Length::ZERO);
    let placed = |variant, box_top| {
        placed_baseline(
            &device(variant),
            (dot * 990, dropped),
            &line,
            (Ties::AwayFromTop, box_top),
            (0, None),
        )
    };
    assert_eq!(
        placed(DroppedSpaceBox::HeldAbove, BoxTop::PageTop),
        dot * 1067
    );
    assert_eq!(
        placed(DroppedSpaceBox::LeftOut, BoxTop::PageTop),
        dot * 1068
    );
    // Below the body's top, the space stays out of the box.
    assert_eq!(
        placed(DroppedSpaceBox::HeldAbove, BoxTop::Lower),
        dot * 1068
    );
}

#[test]
fn a_baseline_whole_dots_below_the_top_rounds_with_the_top_at_the_page_top() {
    use crate::quirks::TopHalves;
    let device = |variant| crate::layout::testing::device_at(600, |p| p.with_variant(variant));
    let dot = device(TopHalves::AwayFromTop).dots(1);
    let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
    // A line that neither single nor multiple spacing places, such as one beside a taller
    // object, with its baseline 300 whole dots below its top: at a top margin of 1,134 twips,
    // 472.5 dots, it takes the fixed-point dot of its top at the body's top on a page, and the
    // half up below it.
    let placed = |variant, baseline, box_top| {
        let line = plain_line_box((dot * 80, dot * 20), dot * 400, baseline);
        placed_baseline(
            &device(variant),
            (twips(1_134), SpaceBefore::Absent),
            &line,
            (Ties::AwayFromTop, box_top),
            (0, None),
        )
    };
    let whole = dot * 300;
    assert_eq!(
        placed(TopHalves::FixedPoint, whole, BoxTop::PageTop),
        dot * (472 + 300)
    );
    assert_eq!(
        placed(TopHalves::FixedPoint, whole, BoxTop::Lower),
        dot * (473 + 300)
    );
    assert_eq!(
        placed(TopHalves::AwayFromTop, whole, BoxTop::PageTop),
        dot * (473 + 300)
    );
    // A baseline off the dot grid rounds with the top as one length, at the page's top too.
    let off = whole + Length::from_units(1_000);
    assert_eq!(
        placed(TopHalves::FixedPoint, off, BoxTop::PageTop),
        placed(TopHalves::FixedPoint, off, BoxTop::Lower)
    );
}

#[test]
fn text_beside_a_taller_object_keeps_its_descent_and_the_extra_of_multiple_spacing() {
    let u = Length::from_units;
    // A text line of 80 above and 20 below the baseline, beside an object 300 tall that puts
    // the baseline 300 below the line top.
    assert_eq!(text_below_object(240, (u(80), u(20)), u(300)), u(320));
    // Spacing of 1.08 lines adds 8 of the text's single line of 100 below the descent.
    assert_eq!(text_below_object(259, (u(80), u(20)), u(300)), u(328));
    assert_eq!(text_below_object(360, (u(80), u(20)), u(300)), u(370));
}

#[test]
fn text_ends_below_single_spacing() {
    let u = Length::from_units;
    let none = Length::ZERO;
    // Below single spacing, a target that keeps the line by its box needs only the box, the
    // single line scaled by the spacing; the other needs the whole single line.
    assert_eq!(
        text_end(
            (u(80), u(20), Some(u(80))),
            LineSpacing::Auto(192),
            none,
            u(64),
            false
        ),
        u(80)
    );
    assert_eq!(
        text_end(
            (u(80), u(20), None),
            LineSpacing::Auto(192),
            none,
            u(64),
            false
        ),
        u(100)
    );
}

#[test]
fn text_ends() {
    let u = Length::from_units;
    let none = Length::ZERO;
    // With automatic spacing the text is the single line, wherever the baseline is.
    assert_eq!(
        text_end(
            (u(80), u(20), None),
            LineSpacing::Auto(276),
            none,
            u(81),
            false
        ),
        u(100)
    );
    // Under a taller object with text, the text ends a descent below the baseline.
    assert_eq!(
        text_end(
            (u(80), u(20), None),
            LineSpacing::Auto(240),
            u(200),
            u(300),
            false
        ),
        u(320)
    );
    // A line of exact height needs its whole height: also when the font reaches below the
    // line, and also when its text ends above the line's bottom.
    let exact = LineSpacing::Exact(u(60));
    assert_eq!(
        text_end((u(80), u(20), None), exact, none, u(40), false),
        u(60)
    );
    assert_eq!(
        text_end((u(40), u(30), None), exact, none, u(48), false),
        u(60)
    );
    assert_eq!(
        text_end((u(40), u(8), None), exact, none, u(48), false),
        u(60)
    );
    // A minimum below the single line leaves a single line, and one above it puts the extra
    // space above the text.
    let at_least = |h: i64| LineSpacing::AtLeast(u(h));
    assert_eq!(
        text_end((u(80), u(20), None), at_least(60), none, u(81), false),
        u(100)
    );
    assert_eq!(
        text_end((u(80), u(20), None), at_least(130), none, u(110), false),
        u(130)
    );
}

#[test]
fn text_ends_for_object_alone() {
    let u = Length::from_units;
    // A tall inline object standing alone without text or underline ends at the baseline without
    // font descent, under both automatic spacing and a smaller at-least minimum; a minimum
    // larger than the object keeps its full minimum height.
    assert_eq!(
        text_end(
            (u(80), u(20), None),
            LineSpacing::Auto(240),
            u(200),
            u(300),
            true
        ),
        u(300)
    );
    assert_eq!(
        text_end(
            (u(80), u(20), None),
            LineSpacing::Auto(360),
            u(200),
            u(300),
            true
        ),
        u(300)
    );
    assert_eq!(
        text_end(
            (u(80), u(20), None),
            LineSpacing::AtLeast(u(150)),
            u(200),
            u(300),
            true
        ),
        u(300)
    );
    assert_eq!(
        text_end(
            (u(80), u(20), None),
            LineSpacing::AtLeast(u(350)),
            u(200),
            u(330),
            true
        ),
        u(350)
    );
}

#[test]
fn alignment_shifts() {
    let u = Length::from_units;
    let offset = |a, last| shift(a, u(100), last).offset;
    assert_eq!(offset(Alignment::Start, false), Length::ZERO);
    assert_eq!(offset(Alignment::Center, false), u(50));
    assert_eq!(offset(Alignment::End, false), u(100));
    assert_eq!(shift(Alignment::Center, u(-30), false).offset, Length::ZERO);
    assert_eq!(shift(Alignment::End, u(-5), false).offset, Length::ZERO);
}

#[test]
fn only_justified_lines_in_mode_15_shrink() {
    let rules = |value| ModeRules::of(CompatibilityMode::read(value));
    let both = Some(Alignment::Both);
    assert_eq!(
        shrink(both, rules(Some(15)), Justification::Word),
        JUSTIFIED_SHRINK
    );
    assert_eq!(
        shrink(both, rules(Some(16)), Justification::Word),
        JUSTIFIED_SHRINK
    );
    assert_eq!(
        shrink(both, rules(Some(14)), Justification::Word),
        Shrink::default()
    );
    assert_eq!(
        shrink(both, rules(None), Justification::Word),
        Shrink::default()
    );
    assert_eq!(
        shrink(Some(Alignment::Start), rules(Some(15)), Justification::Word),
        Shrink::default()
    );
    assert_eq!(
        shrink(both, rules(None), Justification::WordPerfect),
        WORD_PERFECT_SHRINK
    );
    assert_eq!(
        shrink(both, rules(Some(15)), Justification::WordPerfect),
        JUSTIFIED_SHRINK
    );
}

#[test]
fn the_justification_of_wordperfect_holds_below_mode_15_on_a_target_that_follows_it() {
    use crate::quirks::WordPerfectJustification;
    use crate::styles::Settings;
    let take = |variant, mode, asked| {
        let quirks = crate::layout::testing::on_base_with(|p| p.with_variant(variant)).1;
        let settings = Settings {
            mode_rules: ModeRules::of(CompatibilityMode::read(mode)),
            justification: asked,
            ..Settings::default()
        };
        super::decisions::justification(&quirks, &settings)
    };
    let (shrinks, ignored) = (
        WordPerfectJustification::ShrinksLine,
        WordPerfectJustification::Ignored,
    );
    let (word, perfect) = (Justification::Word, Justification::WordPerfect);
    assert_eq!(take(shrinks, None, perfect), perfect);
    assert_eq!(take(shrinks, Some(14), perfect), perfect);
    assert_eq!(take(shrinks, Some(15), perfect), word);
    assert_eq!(take(shrinks, None, word), word);
    assert_eq!(take(ignored, None, perfect), word);
}

#[test]
fn a_tab_to_a_left_stop_past_the_line_end_takes_the_target_s_choice_from_mode_15_only() {
    use crate::quirks::LeftStopPastEnd;
    let to_line_end = |target, value| {
        let quirks = crate::layout::testing::on_base_with(|p| p.with_variant(target)).1;
        let rules = ModeRules::of(CompatibilityMode::read(value));
        super::decisions::line_breaking(&quirks, rules, crate::styles::CompatFlag::Off)
            .left_stops_to_line_end
    };
    for value in [Some(15), Some(16)] {
        assert!(to_line_end(LeftStopPastEnd::ToLineEnd, value));
    }
    for value in [Some(14), Some(12), None] {
        assert!(!to_line_end(LeftStopPastEnd::ToLineEnd, value));
    }
    assert!(!to_line_end(LeftStopPastEnd::ToStop, Some(15)));
    let quirks = crate::layout::testing::on_base().1;
    let trail = |value, flag| {
        super::decisions::line_breaking(
            &quirks,
            ModeRules::of(CompatibilityMode::read(value)),
            flag,
        )
        .trail_spaces
    };
    assert_eq!(
        (
            trail(None, crate::styles::CompatFlag::On),
            trail(Some(14), crate::styles::CompatFlag::On),
            trail(Some(15), crate::styles::CompatFlag::On),
            trail(Some(14), crate::styles::CompatFlag::Off),
        ),
        (
            crate::lines::TrailSpaces::Wrap,
            crate::lines::TrailSpaces::Wrap,
            crate::lines::TrailSpaces::Hang,
            crate::lines::TrailSpaces::Hang,
        )
    );
}

#[test]
fn aligned_text_past_the_line_end_breaks_from_mode_15_only_and_ties_only_on_request() {
    use crate::lines::PastEndText;
    use crate::quirks::AlignedTextPastEnd;
    let past_end_text = |target, value| {
        let quirks = crate::layout::testing::on_base_with(|p| p.with_variant(target)).1;
        let rules = ModeRules::of(CompatibilityMode::read(value));
        super::decisions::line_breaking(&quirks, rules, crate::styles::CompatFlag::Off)
            .past_end_text
    };
    for value in [Some(15), Some(16)] {
        assert_eq!(
            past_end_text(AlignedTextPastEnd::Breaks, value),
            PastEndText::Breaks
        );
    }
    for value in [Some(14), Some(12), None] {
        assert_eq!(
            past_end_text(AlignedTextPastEnd::Breaks, value),
            PastEndText::StaysWhole
        );
    }
    assert_eq!(
        past_end_text(AlignedTextPastEnd::StaysWhole, Some(15)),
        PastEndText::StaysWhole
    );
    assert_eq!(
        (
            PastEndText::Breaks.with_ties(true),
            PastEndText::Breaks.with_ties(false),
            PastEndText::StaysWhole.with_ties(true),
        ),
        (
            PastEndText::BreaksAtEnd,
            PastEndText::Breaks,
            PastEndText::StaysWhole
        )
    );
}

#[test]
fn justification_spreads_or_shrinks() {
    let u = Length::from_units;
    assert_eq!(shift(Alignment::Both, u(100), false).spread, u(100));
    assert_eq!(shift(Alignment::Both, u(100), true).spread, Length::ZERO);
    assert_eq!(shift(Alignment::Both, u(-30), false).spread, u(-30));
    assert_eq!(shift(Alignment::Both, u(-30), true).spread, u(-30));
}

#[test]
fn a_soft_break_line_is_aligned_as_the_last_where_the_option_and_the_target_say_so() {
    use crate::lines::LineEnd;
    use crate::quirks::SoftBreakLine;
    use crate::styles::{Settings, SoftBreakLines};
    let ending = |end| Line {
        end,
        ..Line::default()
    };
    let broken = ending(LineEnd::Break(None));
    let set = Settings {
        soft_break_lines: SoftBreakLines::AsLastLine,
        ..Settings::default()
    };
    let unset = Settings::default();
    let followed =
        super::testing::on_base_with(|p| p.with_variant(SoftBreakLine::OptionFollowed)).1;
    let ignored = super::testing::on_base_with(|p| p.with_variant(SoftBreakLine::Justified)).1;
    assert!(aligned_as_last(&broken, false, &set, &followed));
    for other in [LineEnd::Wrap, LineEnd::PageBreak, LineEnd::ColumnBreak] {
        assert!(!aligned_as_last(&ending(other), false, &set, &followed));
    }
    assert!(!aligned_as_last(&broken, false, &unset, &followed));
    assert!(!aligned_as_last(&broken, false, &set, &ignored));
    assert!(aligned_as_last(
        &ending(LineEnd::Wrap),
        true,
        &unset,
        &ignored
    ));
}

#[test]
fn the_room_below_a_fraction_comes_once() {
    // Double spacing does not double the room below a denominator, and an exact height or a
    // taller object keeps none.
    let u = Length::from_units;
    let none = Length::ZERO;
    assert_eq!(below_text(LineSpacing::Auto(480), none, u(30)), u(30));
    assert_eq!(below_text(LineSpacing::Auto(240), none, u(30)), u(30));
    assert_eq!(below_text(LineSpacing::Exact(u(1)), none, u(30)), none);
    assert_eq!(below_text(LineSpacing::Auto(240), u(5), u(30)), none);
}

#[test]
fn stacks_the_parts_of_a_fraction_over_the_wider_part() {
    use super::measure::stack;
    use crate::body::{GapMinimum, StackMark};
    let glyph = |ch| Piece::Glyph(Glyph::plain(FaceIndex::nth(1), ch));
    let shift = |units| Piece::Shift(Length::from_units(units));
    let bar = |units| Piece::Bar {
        face: FaceIndex::nth(0),
        width: Length::from_units(units),
    };
    let (mut open, mut pieces) = (Vec::new(), Vec::new());
    let mut mark = |mark, pieces: &mut Vec<Piece>| {
        stack(
            &mut open,
            pieces,
            mark,
            (Some(FaceIndex::nth(0)), Length::ZERO, &|_: &[Piece]| {
                Length::ZERO
            }),
        );
    };
    let start = |bar: bool| StackMark::Start {
        bar: bar.then_some(GapMinimum::Line),
        centered: true,
    };
    // A numerator of 20 units over a denominator of 10: the bar is 20 units wide, the
    // denominator starts 5 units in, and the fraction takes 20 units.
    mark(start(true), &mut pieces);
    pieces.extend([glyph('a'), glyph('b')]);
    mark(StackMark::Middle, &mut pieces);
    pieces.push(glyph('c'));
    mark(StackMark::End, &mut pieces);
    let fraction = vec![
        bar(20),
        shift(0),
        glyph('a'),
        glyph('b'),
        shift(-15),
        glyph('c'),
        shift(5),
    ];
    assert_eq!(pieces, fraction);
    assert_eq!(
        pieces.iter().map(crate::lines::advance).sum::<Length>(),
        Length::from_units(20)
    );
    // A fraction without a bar puts down none, and a fraction in its numerator stacks first.
    let mut pieces = Vec::new();
    mark(start(false), &mut pieces);
    mark(start(true), &mut pieces);
    pieces.extend([glyph('a'), glyph('b')]);
    mark(StackMark::Middle, &mut pieces);
    pieces.push(glyph('c'));
    mark(StackMark::End, &mut pieces);
    mark(StackMark::Middle, &mut pieces);
    pieces.extend([glyph('d'), glyph('e'), glyph('f')]);
    mark(StackMark::End, &mut pieces);
    let mut nested = vec![shift(5)];
    nested.extend(fraction);
    nested.extend([shift(-25), glyph('d'), glyph('e'), glyph('f'), shift(0)]);
    assert_eq!(pieces, nested);
    // The scripts of a sub-superscript both start at the stack's start, without a bar, and
    // the stack takes the room of the wider one.
    let mut pieces = Vec::new();
    let scripts = StackMark::Start {
        bar: None,
        centered: false,
    };
    mark(scripts, &mut pieces);
    pieces.push(glyph('i'));
    mark(StackMark::Middle, &mut pieces);
    pieces.extend([glyph('n'), glyph('m')]);
    mark(StackMark::End, &mut pieces);
    let stacked = vec![
        shift(0),
        glyph('i'),
        shift(-10),
        glyph('n'),
        glyph('m'),
        shift(0),
    ];
    assert_eq!(pieces, stacked);
    assert_eq!(
        pieces.iter().map(crate::lines::advance).sum::<Length>(),
        Length::from_units(20)
    );
}

#[test]
fn starts_the_lower_limit_beside_a_large_operator_left_of_the_upper_one() {
    use super::measure::stack;
    use crate::body::StackMark;
    let glyph = |ch| Piece::Glyph(Glyph::plain(FaceIndex::nth(1), ch));
    let shift = |units| Piece::Shift(Length::from_units(units));
    let beside = |lower: &[char], upper: &[char]| {
        let (mut open, mut pieces) = (Vec::new(), Vec::new());
        let none = |_: &[Piece]| Length::ZERO;
        let lead = (
            Some(FaceIndex::nth(0)),
            Length::from_units(4),
            &none as &dyn Fn(&[Piece]) -> Length,
        );
        for (mark, part) in [
            (StackMark::StartBeside('\u{222B}'), lower),
            (StackMark::Middle, upper),
        ] {
            stack(&mut open, &mut pieces, mark, lead);
            pieces.extend(part.iter().map(|&ch| glyph(ch)));
        }
        stack(&mut open, &mut pieces, StackMark::End, lead);
        pieces
    };
    // The lower limit starts 4 units left of the upper one, and the stack ends where the
    // upper limit, which ends later, ends.
    let both = beside(&['i'], &['n', 'm']);
    let expected = vec![
        shift(-4),
        glyph('i'),
        shift(-6),
        glyph('n'),
        glyph('m'),
        shift(0),
    ];
    assert_eq!(both, expected);
    assert_eq!(
        both.iter().map(crate::lines::advance).sum::<Length>(),
        Length::from_units(20)
    );
    // A lower limit alone ends 4 units before its own width.
    let lower = beside(&['i'], &[]);
    assert_eq!(lower, vec![shift(-4), glyph('i'), shift(-6), shift(6)]);
    assert_eq!(
        lower.iter().map(crate::lines::advance).sum::<Length>(),
        Length::from_units(6)
    );
}

#[test]
fn a_word_perfect_line_narrows_its_spaces_by_a_quarter_then_its_pieces_in_whole_dots() {
    use super::line::shift::Narrowing;
    let u = Length::from_units;
    let line = |text: &str, advance: &dyn Fn(char) -> i64| {
        let mut x = 0;
        Line {
            placed: text
                .chars()
                .map(|ch| {
                    let placed = Placed {
                        piece: Piece::Glyph(Glyph::plain(FaceIndex::nth(0), ch)),
                        x: u(x),
                        advance: u(advance(ch)),
                        leader: None,
                        tab: None,
                    };
                    x += advance(ch);
                    placed
                })
                .collect(),
            ..Line::default()
        }
    };
    let at = |narrowing: Narrowing| (0..6).map(|i| narrowing.at(i).units()).collect::<Vec<_>>();
    // A space of 8 gives up a quarter, 2, of an overrun of 5; the 3 dots left go to the last
    // three pieces.
    let proportional = line("aa bb", &|ch| if ch == ' ' { 8 } else { 20 });
    let (taken, narrowing) = Narrowing::of(&proportional, u(5), u(1)).unwrap();
    assert_eq!(taken, u(2));
    assert_eq!(at(narrowing), vec![0, 0, -1, -1, -1, 0]);
    // Where every piece has one advance, the spaces give up nothing: 7 is 4 dots of 2, to the
    // nearest, one each for the last four pieces; 24 is 12 dots, 2 each and one more for the
    // last two.
    let fixed = line("aa aa", &|_| 10);
    let (taken, narrowing) = Narrowing::of(&fixed, u(7), u(2)).unwrap();
    assert_eq!(taken, Length::ZERO);
    assert_eq!(at(narrowing), vec![0, -2, -2, -2, -2, 0]);
    let (_, narrowing) = Narrowing::of(&fixed, u(24), u(2)).unwrap();
    assert_eq!(at(narrowing), vec![-4, -4, -4, -6, -6, 0]);
    assert!(Narrowing::of(&fixed, Length::ZERO, u(2)).is_none());
}

#[test]
fn justification_spreads_over_inner_spaces() {
    let piece = |ch| Piece::Glyph(Glyph::plain(FaceIndex::nth(0), ch));
    let line = Line {
        placed: "a b c "
            .chars()
            .enumerate()
            .map(|(i, ch)| Placed {
                piece: piece(ch),
                x: Length::from_units(i64::try_from(i).unwrap() * 10),
                advance: Length::from_units(10),
                leader: None,
                tab: None,
            })
            .collect(),
        ..Line::default()
    };
    let shares = |line: &Line, mark_shrink| {
        Shift {
            offset: Length::ZERO,
            spread: Length::from_units(31),
        }
        .space_shares(line, mark_shrink)
    };
    assert_eq!(
        shares(&line, MarkShrink::None),
        SpaceShares {
            per_space: Length::from_units(15),
            rest: Length::from_units(1),
        }
    );
    assert_eq!(
        shares(&Line::default(), MarkShrink::None),
        SpaceShares::default()
    );
    assert_eq!(
        shares(&line, MarkShrink::Uniform(Length::from_units(-2))),
        SpaceShares::default()
    );
}

#[test]
fn places_glyphs_in_their_paragraph_in_utf16_code_units() {
    let glyph = |ch| Piece::Glyph(Glyph::plain(FaceIndex::nth(0), ch));
    // A tab counts as one character, and a character beyond the BMP as two.
    let mut pieces = vec![glyph('a'), Piece::Tab(None), glyph('😀'), glyph('b')];
    place_in_paragraph(&mut pieces);
    let places: Vec<u32> = pieces
        .iter()
        .filter_map(|p| match p {
            Piece::Glyph(g) => Some(g.place.in_paragraph),
            _ => None,
        })
        .collect();
    assert_eq!(places, [0, 2, 4]);
}

/// The indexes of the spaces of `text` that stand beside East Asian text, with a tab piece for
/// each tab and a glyph piece for each other character.
fn spaces_beside_east_asian_in(text: &str) -> Vec<usize> {
    let pieces: Vec<Piece> = text
        .chars()
        .map(|ch| {
            if ch == '\t' {
                return Piece::Tab(None);
            }
            Piece::Glyph(Glyph::plain(FaceIndex::nth(0), ch))
        })
        .collect();
    spaces_beside_east_asian(&pieces)
}

#[test]
fn finds_the_spaces_next_to_east_asian_text_and_among_them() {
    let found = spaces_beside_east_asian_in;
    assert_eq!(found("AB CD EF 文字"), [8]);
    assert_eq!(found("文字 AB CD EF"), [2]);
    assert_eq!(found("   文字"), [0, 1, 2]);
    assert_eq!(found("（  年度）"), [1, 2]);
    assert_eq!(found("2024 年 11 月"), [4, 6, 9]);
}

#[test]
fn keeps_latin_spaces_and_spaces_beyond_a_tab() {
    let found = spaces_beside_east_asian_in;
    assert_eq!(found("AB CD EF"), Vec::<usize>::new());
    assert_eq!(found("AB \t文字"), Vec::<usize>::new());
    // A no-break space is not one of the spaces.
    assert_eq!(found("文\u{00A0}字"), Vec::<usize>::new());
}

#[test]
fn balanced_spaces_matches_consecutive_leading_break_cjk_and_nbsp_rules() {
    let cases: [(&str, &[(usize, bool)]); 19] = [
        ("A B", &[]),
        ("A  B", &[(1, false), (2, false)]),
        (" A", &[(0, false)]),
        ("A\n B", &[(2, false)]),
        ("A\t B", &[(2, false)]),
        ("A 文", &[(1, false)]),
        ("文 B", &[(1, false)]),
        ("文 字", &[(1, true)]),
        ("文  字", &[(1, false), (2, false)]),
        ("A\u{00A0}B", &[]),
        ("A\u{00A0}", &[(1, false)]),
        ("A\u{00A0}\nB", &[(1, false)]),
        ("A\u{00A0}\tB", &[]),
        ("\u{00A0}", &[]),
        ("文\u{00A0}", &[]),
        ("A\u{00A0}\u{00A0}B", &[(1, false), (2, false)]),
        ("\u{00A0}\u{00A0}B", &[]),
        ("文\u{00A0}\u{00A0}字", &[]),
        ("A \u{00A0}B", &[(1, false), (2, false)]),
    ];
    for (text, expected) in cases {
        let pieces: Vec<Piece> = text
            .chars()
            .map(|ch| match ch {
                '\t' => Piece::Tab(None),
                '\n' => Piece::LineBreak(None),
                _ => Piece::Glyph(Glyph::plain(FaceIndex::nth(0), ch)),
            })
            .collect();
        let got: Vec<(usize, bool)> = balanced_spaces(&pieces)
            .into_iter()
            .map(|s| (s.index, s.between_east_asian))
            .collect();
        assert_eq!(got, expected, "case {text:?}");
    }

    // Spaces in right-to-left (`w:rtl`) runs are not balanced.
    let rtl_pieces: Vec<Piece> = "A  B"
        .chars()
        .map(|ch| {
            let mut g = Glyph::plain(FaceIndex::nth(0), ch);
            g.direction = crate::text::RunDirection::of(true, None);
            Piece::Glyph(g)
        })
        .collect();
    assert_eq!(balanced_spaces(&rtl_pieces), Vec::new());

    // Ligature continuations (`part: true`) and zero-width anchors do not act as line starts.
    let mut lig = Glyph::plain(FaceIndex::nth(0), 'i');
    lig.part = true;
    let pieces = vec![
        Piece::Glyph(Glyph::plain(FaceIndex::nth(0), 'f')),
        Piece::Glyph(lig),
        Piece::Anchor(0),
        Piece::Glyph(Glyph::plain(FaceIndex::nth(0), ' ')),
        Piece::Glyph(Glyph::plain(FaceIndex::nth(0), 'x')),
    ];
    assert_eq!(balanced_spaces(&pieces), Vec::new());

    // Single plain spaces immediately adjacent to dynamic page-number fields (`PAGE`/`NUMPAGES`)
    // balance on both sides, while ordinary spaces elsewhere in the same paragraph do not.
    let hdr_pieces: Vec<Piece> = "a b 1 of 2 c"
        .chars()
        .map(|ch| Piece::Glyph(Glyph::plain(FaceIndex::nth(0), ch)))
        .collect();
    let hdr_got: Vec<usize> = balanced_spaces_with_fields(&hdr_pieces, &[4..5, 9..10], &[])
        .into_iter()
        .map(|s| s.index)
        .collect();
    assert_eq!(hdr_got, vec![3, 5, 8, 10]);
}

#[test]
fn balanced_spaces_includes_inline_equation_neighbors_and_leading_nbsp() {
    // Plain spaces immediately before, between, and after inline equations (`m:oMath` ranges)
    // balance, while ordinary spaces elsewhere in the same paragraph stay unbalanced.
    let pieces: Vec<Piece> = "a b x y c d"
        .chars()
        .map(|ch| Piece::Glyph(Glyph::plain(FaceIndex::nth(0), ch)))
        .collect();
    let got: Vec<usize> = balanced_spaces_with_fields(&pieces, &[], &[(4, 5), (6, 7)])
        .into_iter()
        .map(|s| s.index)
        .collect();
    assert_eq!(got, vec![3, 5, 7]);

    // A single NBSP immediately before an inline equation (preceded by a non-EA, non-equation
    // glyph) balances, whereas a single NBSP immediately after an inline equation does not.
    let nbsp_pieces: Vec<Piece> = "a\u{00A0}x\u{00A0}b"
        .chars()
        .map(|ch| Piece::Glyph(Glyph::plain(FaceIndex::nth(0), ch)))
        .collect();
    let nbsp_got: Vec<usize> = balanced_spaces_with_fields(&nbsp_pieces, &[], &[(2, 3)])
        .into_iter()
        .map(|s| s.index)
        .collect();
    assert_eq!(nbsp_got, vec![1]);

    // Non-glyph math pieces (such as `Piece::Shift` at the edge of a fraction) inside an
    // equation range also trigger space balancing on both sides.
    let shift_pieces = vec![
        Piece::Glyph(Glyph::plain(FaceIndex::nth(0), 'a')),
        Piece::Glyph(Glyph::plain(FaceIndex::nth(0), ' ')),
        Piece::Shift(Length::from_units(100)),
        Piece::Glyph(Glyph::plain(FaceIndex::nth(0), 'x')),
        Piece::Shift(Length::from_units(100)),
        Piece::Glyph(Glyph::plain(FaceIndex::nth(0), ' ')),
        Piece::Glyph(Glyph::plain(FaceIndex::nth(0), 'b')),
    ];
    let shift_got: Vec<usize> = balanced_spaces_with_fields(&shift_pieces, &[], &[(2, 5)])
        .into_iter()
        .map(|s| s.index)
        .collect();
    assert_eq!(shift_got, vec![1, 5]);
}

#[test]
fn balanced_spaces_includes_east_asian_side_punctuation_and_excludes_pua() {
    // Spaces next to East Asian-side punctuation/symbols (e.g. —, □, “, · with FontSide::EastAsian)
    // balance, while the same codepoints on the Latin side and PUA symbols do not.
    let ea_punct = |ch: char, side: crate::text::FontSide| -> Vec<usize> {
        let mut g = Glyph::plain(FaceIndex::nth(0), ch);
        g.side = side;
        let pieces = vec![
            Piece::Glyph(g),
            Piece::Glyph(Glyph::plain(FaceIndex::nth(0), ' ')),
            Piece::Glyph(Glyph::plain(FaceIndex::nth(0), '2')),
        ];
        balanced_spaces(&pieces)
            .into_iter()
            .map(|s| s.index)
            .collect()
    };
    for ch in ['—', '□', '“', '”', '…', '①', '·'] {
        assert_eq!(ea_punct(ch, crate::text::FontSide::EastAsian), vec![1]);
        assert_eq!(
            ea_punct(ch, crate::text::FontSide::Other),
            Vec::<usize>::new()
        );
    }
    assert_eq!(
        ea_punct('\u{F0A3}', crate::text::FontSide::EastAsian),
        Vec::<usize>::new()
    );
}

#[test]
fn balanced_spaces_skips_run_leading_no_break_spaces() {
    let balanced_idx = |runs: &[&str]| -> Vec<usize> {
        let pieces: Vec<Piece> = runs
            .iter()
            .flat_map(|run| {
                run.chars().enumerate().map(|(i, ch)| {
                    let mut g = Glyph::plain(FaceIndex::nth(0), ch);
                    g.starts_run = i == 0;
                    Piece::Glyph(g)
                })
            })
            .collect();
        balanced_spaces(&pieces)
            .into_iter()
            .map(|s| s.index)
            .collect()
    };
    let cases: [(&[&str], &[usize]); 14] = [
        (&["AA", "\u{00A0}\u{00A0}\u{00A0}"], &[]),
        (&["AA", "\u{00A0}\u{00A0}", "BB"], &[]),
        (&["A", "A\u{00A0}\u{00A0}"], &[2, 3]),
        (&["AA\u{00A0}\u{00A0}", "\u{00A0}\u{00A0}\u{00A0}"], &[2, 3]),
        (&["AA\u{00A0}", "\u{00A0}", "BB"], &[2]),
        (&["AA ", "\u{00A0}\u{00A0}", "BB"], &[2]),
        (&["AA", "\u{00A0}\u{00A0} ", "BB"], &[4]),
        (&["AA", " \u{00A0}\u{00A0}", "BB"], &[2, 3, 4]),
        (&["AA", "\u{00A0} \u{00A0}", "BB"], &[3, 4]),
        (&["AA", "  ", "BB"], &[2, 3]),
        (&["AA ", " ", "BB"], &[2, 3]),
        (&["AA", "\u{00A0}\u{00A0}", "\u{00A0}\u{00A0}", "BB"], &[]),
        (&["A1\u{00A0}甲"], &[2]),
        (&["A1\u{00A0}BB"], &[]),
    ];
    for (runs, expected) in cases {
        assert_eq!(balanced_idx(runs), expected, "runs {runs:?}");
    }
    let mut own_pieces: Vec<Piece> = "AA\u{00A0}\u{00A0}BB"
        .chars()
        .map(|ch| {
            let mut g = Glyph::plain(FaceIndex::nth(0), ch);
            if ch == '\u{00A0}' {
                g.no_break_space_width = crate::text::NoBreakSpaceWidth::OwnGlyph;
            }
            Piece::Glyph(g)
        })
        .collect();
    assert_eq!(balanced_spaces(&own_pieces), []);
    if let Piece::Glyph(g) = &mut own_pieces[2] {
        g.no_break_space_width = crate::text::NoBreakSpaceWidth::PlainSpace;
    }
    assert_eq!(
        balanced_spaces(&own_pieces)
            .into_iter()
            .map(|s| s.index)
            .collect::<Vec<_>>(),
        vec![2]
    );
}

#[test]
fn space_balance_gates_literal_non_east_asian_charset_on_cjk_text() {
    let mut quirks = crate::profile::Profile::base().quirks();
    quirks.east_asian_auto_space = crate::quirks::EastAsianAutoSpace::AverageWidthHalf;
    let settings = crate::styles::Settings {
        full_width_spacing: crate::styles::FullWidthSpacing::Twice,
        ..crate::styles::Settings::default()
    };
    let active = super::decisions::SpaceBalance::ConsecutiveAndLeading {
        width_share_mode: true,
    };
    assert_eq!(
        super::decisions::space_balance(
            &quirks,
            &settings,
            crate::text::EastAsianDefault::LiteralEastAsian,
            true,
            false,
            (false, true),
        ),
        active
    );
    assert_eq!(
        super::decisions::space_balance(
            &quirks,
            &settings,
            crate::text::EastAsianDefault::LiteralNonEastAsianCharset,
            true,
            false,
            (false, true),
        ),
        super::decisions::SpaceBalance::None
    );
    assert_eq!(
        super::decisions::space_balance(
            &quirks,
            &settings,
            crate::text::EastAsianDefault::LiteralNonEastAsianCharset,
            true,
            true,
            (false, true),
        ),
        active
    );
}

/// A line of `text` whose characters are 10 wide.
fn line_of(text: &str) -> Line {
    Line {
        placed: text
            .chars()
            .enumerate()
            .map(|(i, ch)| Placed {
                piece: Piece::Glyph(Glyph::plain(FaceIndex::nth(0), ch)),
                x: Length::from_units(i64::try_from(i).unwrap() * 10),
                advance: Length::from_units(10),
                leader: None,
                tab: None,
            })
            .collect(),
        ..Line::default()
    }
}

#[test]
fn tells_the_lines_that_hold_a_glyph_besides_white_space_or_besides_the_ascii_space() {
    // (text, a glyph besides white space, a glyph besides the ASCII space): no-break space
    // (`U+00A0`) counts as a glyph for both, while ideographic and other Unicode spaces only count
    // as besides the ASCII space.
    let cases = [
        ("", false, false),
        ("   ", false, false),
        ("\u{00A0}\u{00A0}", true, true),
        ("\u{3000}", false, true),
        (" \u{2003} ", false, true),
        (" a ", true, true),
        ("\u{00A0}a", true, true),
    ];
    for (text, besides_white_space, besides_ascii_space) in cases {
        let line = line_of(text);
        assert_eq!(
            (
                holds_glyph_besides_white_space(&line),
                holds_glyph_besides_ascii_space(&line)
            ),
            (besides_white_space, besides_ascii_space),
            "{text:?}"
        );
    }
}

#[test]
fn inner_blank_halves_give_up_the_overrun_and_a_last_closing_mark_keeps_its_half() {
    let line = line_of;
    let u = Length::from_units;
    // Two inner halves, after the first two marks; the last mark ends the line.
    assert_eq!(
        compressed_marks(&line("永、永、永、"), u(-20), MarkSides::BlankHalf),
        Some(u(-10))
    );
    // The shares round toward the larger shrink, so that the line fits.
    assert_eq!(
        compressed_marks(&line("永、永、永、"), u(-21), MarkSides::BlankHalf),
        Some(u(-11))
    );
    // An opening mark's blank half lies before it.
    assert_eq!(
        compressed_marks(&line("永「永、永"), u(-20), MarkSides::BlankHalf),
        Some(u(-10))
    );
    assert_eq!(
        compressed_marks(&line("永、永、永、"), u(5), MarkSides::BlankHalf),
        None
    );
    assert_eq!(
        compressed_marks(&line("永永永"), u(-20), MarkSides::BlankHalf),
        None
    );
}

#[test]
fn the_blank_after_an_end_marks_ink_is_half_its_em_or_a_quarter_when_it_is_centered() {
    let u = Length::from_units;
    // Each glyph of `line_of` is 10 wide, with an em of 10.
    assert_eq!(
        end_mark_blank(&line_of("永、永、"), MarkSides::BlankHalf),
        u(5)
    );
    assert_eq!(
        end_mark_blank(&line_of("永、永。"), MarkSides::Centered),
        u(2)
    );
    assert_eq!(
        end_mark_blank(&line_of("永、永」"), MarkSides::Centered),
        u(5)
    );
    assert_eq!(
        end_mark_blank(&line_of("永、永永"), MarkSides::BlankHalf),
        u(0)
    );
    assert_eq!(
        end_mark_blank(&line_of("永、永！"), MarkSides::Centered),
        u(0)
    );
    assert_eq!(
        end_mark_blank(&line_of("永、永！"), MarkSides::BlankHalf),
        u(5)
    );
}

#[test]
fn a_centered_end_mark_shares_the_overrun_with_the_inner_marks() {
    let u = Length::from_units;
    let sides = MarkSides::Centered;
    let shares = CenteredEnd::Shares;
    // Glyphs 10 wide: the full stop's right blank quarter is 2.
    let one = line_of("永、永永。");
    assert_eq!(end_mark_share(&one, u(2), sides, (shares, u(1))), None);
    // Past the quarter, the comma and the full stop each take half the overrun, and the gap
    // before the stop gives what is left after its right quarter.
    let (shrink, _, share) = end_mark_share(&one, u(10), sides, (shares, u(1))).unwrap();
    assert_eq!(shrink.for_half(u(5)), u(-5));
    assert_eq!((share.before(3), share.before(4)), (u(0), u(-3)));
    // A mark that does not stand in the middle of its em, and sides that do not split, share
    // nothing.
    assert_eq!(
        end_mark_share(&line_of("永、永永」"), u(10), sides, (shares, u(1))),
        None
    );
    assert_eq!(
        end_mark_share(&one, u(10), MarkSides::BlankHalf, (shares, u(1))),
        None
    );
}

#[test]
fn a_centered_end_marks_share_below_its_quarter_widens_the_last_gaps() {
    let u = Length::from_units;
    let sides = MarkSides::Centered;
    let shares = CenteredEnd::Shares;
    // A full stop 100 wide after three inner commas: its quarter is 25, and each of the four
    // takes 8 of an overrun of 30. The 17 left over widen the last gaps by about one dot each:
    // four gaps of 4 with dots of 4, the last one taking the rest.
    let mut three = line_of("永、永、永、永。");
    if let Some(Placed {
        piece: Piece::Glyph(glyph),
        ..
    }) = three.placed.last_mut()
    {
        glyph.advance = u(100);
    }
    let (shrink, _, share) = end_mark_share(&three, u(30), sides, (shares, u(4))).unwrap();
    assert_eq!(shrink.for_half(u(5)), u(-8));
    let befores = |share: super::line::shift::EndMarkShare| -> Vec<i64> {
        (0..8).map(|index| share.before(index).units()).collect()
    };
    assert_eq!(befores(share), [0, 0, 0, 0, 4, 4, 4, 5]);
    // With dots of 1, every gap before the stop widens, no more.
    let (_, _, share) = end_mark_share(&three, u(30), sides, (shares, u(1))).unwrap();
    assert_eq!(befores(share), [0, 2, 2, 2, 2, 2, 2, 5]);
}

#[test]
fn where_word_may_hang_a_mark_a_centered_end_mark_stays_within_the_line() {
    let u = Length::from_units;
    // Glyphs 10 wide: the comma's blank half is 5 and the full stop's right quarter 2. Past the
    // quarter, the full stop's box stays within the line while the comma can give the overrun,
    // and up to the quarter nothing shrinks.
    let one = line_of("永、永永。");
    let kept = |over| {
        end_mark_share(
            &one,
            u(over),
            MarkSides::Centered,
            (CenteredEnd::StaysIn, u(1)),
        )
    };
    let befores = |share: super::line::shift::EndMarkShare| -> Vec<i64> {
        (0..5).map(|index| share.before(index).units()).collect()
    };
    assert_eq!(
        kept(5),
        Some((
            MarkShrink::Floor(u(0)),
            super::line::shift::AutoSpaceSpread::default(),
            super::line::shift::EndMarkShare::default()
        ))
    );
    assert_eq!(kept(2), None);
    // A rest of up to the quarter past the comma's half comes from the characters, one dot
    // each from the end: the full stop's dot lies past the width, and the gap before it gives
    // the other.
    let (shrink, _, share) = kept(7).unwrap();
    assert_eq!(
        (shrink.for_half(u(5)), befores(share)),
        (u(-5), vec![0, 0, 0, 0, -1])
    );
    // Past that, the full stop takes a share as where the paragraph hangs no mark.
    let (shrink, _, share) = kept(10).unwrap();
    assert_eq!(
        (shrink.for_half(u(5)), befores(share)),
        (u(-5), vec![0, 0, 0, 0, -3])
    );
}

#[test]
fn where_word_may_hang_a_mark_the_characters_give_the_rest_in_rounds_of_dots() {
    let u = Length::from_units;
    // Glyphs 100 wide: the comma gives 50 and the full stop's right quarter is 25. A rest of
    // 25 holds 6 dots of 4: each of the five characters gives one, and the full stop's second
    // lies past the width.
    let mut one = line_of("永、永永。");
    for (i, placed) in one.placed.iter_mut().enumerate() {
        placed.x = u(i64::try_from(i).unwrap() * 100);
        placed.advance = u(100);
        if let Piece::Glyph(glyph) = &mut placed.piece {
            glyph.advance = u(100);
        }
    }
    let befores = |dot| -> Vec<i64> {
        let (shrink, _, share) = end_mark_share(
            &one,
            u(75),
            MarkSides::Centered,
            (CenteredEnd::StaysIn, u(dot)),
        )
        .unwrap();
        assert_eq!(shrink.for_half(u(50)), u(-50));
        (0..5).map(|index| share.before(index).units()).collect()
    };
    assert_eq!(befores(4), [0, -4, -4, -4, -4]);
    // 8 dots of 3: one round of five, and three more from the end.
    assert_eq!(befores(3), [0, -3, -3, -6, -6]);
}

#[test]
fn an_exclamation_mark_gives_up_no_shrink_in_traditional_chinese_or_japanese() {
    let u = Length::from_units;
    let bang = line_of("永！永永");
    assert_eq!(
        compressed_marks(&bang, u(-20), MarkSides::BlankHalf),
        Some(u(-20))
    );
    assert_eq!(compressed_marks(&bang, u(-20), MarkSides::Centered), None);
    assert_eq!(compressed_marks(&bang, u(-20), MarkSides::Japanese), None);
}

#[test]
fn japanese_middle_dot_counts_and_splits_shrink_only_for_japanese() {
    let u = Length::from_units;
    let jp_dot = line_of("所属・役職");
    assert_eq!(
        compressed_marks(&jp_dot, u(-20), MarkSides::Japanese),
        Some(u(-20))
    );
    assert_eq!(
        compressed_marks(&jp_dot, u(-20), MarkSides::BlankHalf),
        None
    );
    assert_eq!(compressed_marks(&jp_dot, u(-20), MarkSides::Centered), None);
    assert_eq!(
        (0..jp_dot.placed.len())
            .map(|index| inner_mark_shrink_before(
                &jp_dot,
                index,
                MarkShrink::Uniform(u(-10)),
                MarkSides::Japanese
            ))
            .collect::<Vec<_>>(),
        [u(0), u(0), u(-5), u(-5), u(0)]
    );
    let jp_comma = line_of("所属、役職");
    assert_eq!(
        (0..jp_comma.placed.len())
            .map(|index| inner_mark_shrink_before(
                &jp_comma,
                index,
                MarkShrink::Uniform(u(-10)),
                MarkSides::Japanese
            ))
            .collect::<Vec<_>>(),
        [u(0), u(0), u(0), u(-10), u(0)]
    );
}

#[test]
fn closed_kerned_punctuation_marks_do_not_shrink_a_second_time() {
    let u = Length::from_units;
    // Traditional Chinese `」，`: `」` was closed by kerning; only `，` splits its shrink.
    let mut tw_pair = line_of("甲」，乙");
    if let Some(Piece::Glyph(close)) = tw_pair.placed.get_mut(1).map(|p| &mut p.piece) {
        close.punctuation_half = crate::text::PunctuationHalf::Closed;
    }
    assert_eq!(
        compressed_marks(&tw_pair, u(-20), MarkSides::Centered),
        Some(u(-20))
    );
    assert_eq!(
        (0..tw_pair.placed.len())
            .map(|index| inner_mark_shrink_before(
                &tw_pair,
                index,
                MarkShrink::Uniform(u(-20)),
                MarkSides::Centered
            ))
            .collect::<Vec<_>>(),
        [u(0), u(0), u(-10), u(-10)]
    );

    // Simplified Chinese `「「`: second `「` was closed by kerning; only first `「` shrinks.
    let mut cn_opens = line_of("甲「「乙");
    if let Some(Piece::Glyph(second)) = cn_opens.placed.get_mut(2).map(|p| &mut p.piece) {
        second.punctuation_half = crate::text::PunctuationHalf::Closed;
    }
    assert_eq!(
        compressed_marks(&cn_opens, u(-20), MarkSides::BlankHalf),
        Some(u(-20))
    );
    assert_eq!(
        (0..cn_opens.placed.len())
            .map(|index| inner_mark_shrink_before(
                &cn_opens,
                index,
                MarkShrink::Uniform(u(-20)),
                MarkSides::BlankHalf
            ))
            .collect::<Vec<_>>(),
        [u(0), u(-20), u(0), u(0)]
    );
}

#[test]
fn a_centered_mark_gives_up_half_its_share_on_each_side_and_the_line_total_stays() {
    let u = Length::from_units;
    let line = line_of("永，永）永，");
    let shrinks = |sides| {
        (0..line.placed.len())
            .map(|index| inner_mark_shrink_before(&line, index, MarkShrink::Uniform(u(-10)), sides))
            .collect::<Vec<_>>()
    };
    // The inner comma moves by half the share and the ideograph after it by the whole share;
    // the closing bracket keeps its place and the comma at the end keeps its blank half.
    assert_eq!(
        shrinks(MarkSides::Centered),
        [u(0), u(-5), u(-5), u(0), u(-10), u(0)]
    );
    assert_eq!(
        shrinks(MarkSides::BlankHalf),
        [u(0), u(0), u(-10), u(0), u(-10), u(0)]
    );
}

#[test]
fn tells_the_marks_that_stand_in_the_middle_of_their_em() {
    for ch in ['，', '、', '。', '；', '：'] {
        assert!(crate::lines::centered_mark(ch), "{ch}");
    }
    for ch in ['）', '「', '」', '永', ','] {
        assert!(!crate::lines::centered_mark(ch), "{ch}");
    }
}

#[test]
fn room_left_spreads_over_the_gaps_of_a_line_without_spaces() {
    let u = Length::from_units;
    assert_eq!(spread_over_gaps(&line_of("永、永、永、"), u(10)), u(2));
    assert_eq!(spread_over_gaps(&line_of("永 永"), u(10)), Length::ZERO);
    assert_eq!(spread_over_gaps(&line_of("永、永"), u(-10)), Length::ZERO);
    // Only the gaps that touch a full-width character take a share.
    assert_eq!(spread_over_gaps(&line_of("永abc永"), u(10)), u(5));
    assert_eq!(spread_over_gaps(&line_of("www.abc"), u(10)), Length::ZERO);
}

fn line_with_auto_space(text: &str, auto_at: &[(usize, i64)]) -> Line {
    let mut line = line_of(text);
    for &(i, w) in auto_at {
        if let Piece::Glyph(g) = &mut line.placed[i].piece {
            g.trailing_auto_space = Length::from_units(w);
        }
    }
    line
}

#[test]
fn east_asian_gap_spread_expands_auto_space_before_full_width_gaps() {
    let u = Length::from_units;
    // "永永1永永" has 4 full-width gaps (indices 1,2,3,4) and 2 autoSpace gaps (before 2 and 3).
    let no_sp = line_with_auto_space("永永1永永", &[(1, 40), (2, 40)]);
    let (auto, gap, sp) =
        east_asian_gap_spread(&no_sp, u(60), None, crate::text::Faces::EMPTY, |_| {
            Length::ZERO
        });
    assert_eq!((gap.width, sp), (Length::ZERO, None));
    assert_eq!(
        (
            auto.before(&no_sp, 1),
            auto.before(&no_sp, 2),
            auto.before(&no_sp, 3)
        ),
        (Length::ZERO, u(30), u(30))
    );
    // Past the 80-unit autoSpace cap, the leftover 40 spreads equally over all 4 full-width gaps.
    let (auto, gap, sp) =
        east_asian_gap_spread(&no_sp, u(120), None, crate::text::Faces::EMPTY, |_| {
            Length::ZERO
        });
    assert_eq!((gap.width, sp), (u(10), None));
    assert_eq!(
        (auto.before(&no_sp, 2), auto.before(&no_sp, 3)),
        (u(40), u(40))
    );
    // Unequal autoSpace widths share proportionally (40:30).
    let unequal = line_with_auto_space("永1永", &[(0, 40), (1, 30)]);
    let (auto, gap, _) =
        east_asian_gap_spread(&unequal, u(70), None, crate::text::Faces::EMPTY, |_| {
            Length::ZERO
        });
    assert_eq!(gap.width, Length::ZERO);
    assert_eq!(
        (auto.before(&unequal, 1), auto.before(&unequal, 2)),
        (u(40), u(30))
    );
}

#[test]
fn east_asian_gap_spread_caps_spaces_and_spills_to_auto_space() {
    let u = Length::from_units;
    // 1 ASCII space (advance 10) + 2 autoSpace (40 each) + 2 CJK gaps ("永a a永"):
    // Mode 15+ caps the space at half its width (5), mode <=14 at its supplied target cap (10).
    let mixed = line_with_auto_space("永a a永", &[(0, 40), (3, 40)]);
    let (auto15, gap15, sp15) =
        east_asian_gap_spread(&mixed, u(45), None, crate::text::Faces::EMPTY, |_| {
            Length::ZERO
        });
    assert_eq!((gap15.width, sp15), (Length::ZERO, Some(u(5))));
    assert_eq!(
        (auto15.before(&mixed, 1), auto15.before(&mixed, 4)),
        (u(20), u(20))
    );
    let (auto14, gap14, sp14) = east_asian_gap_spread(
        &mixed,
        u(45),
        Some(u(10)),
        crate::text::Faces::EMPTY,
        |_| Length::ZERO,
    );
    assert_eq!((gap14.width, sp14), (Length::ZERO, Some(u(10))));
    assert_eq!(
        (auto14.before(&mixed, 1), auto14.before(&mixed, 4)),
        (u(17), u(17))
    );
    // Pure Latin line with ASCII space stays completely uncapped in both mode 15+ and mode <=14.
    let latin = line_of("abc def");
    let latin15 = east_asian_gap_spread(&latin, u(100), None, crate::text::Faces::EMPTY, |_| {
        Length::ZERO
    });
    let latin14 = east_asian_gap_spread(
        &latin,
        u(100),
        Some(u(5)),
        crate::text::Faces::EMPTY,
        |_| Length::ZERO,
    );
    assert_eq!(
        (
            (latin15.0, latin15.1.width, latin15.2),
            (latin14.0, latin14.1.width, latin14.2),
        ),
        (
            (AutoSpaceSpread::default(), Length::ZERO, None),
            (AutoSpaceSpread::default(), Length::ZERO, None),
        )
    );
}

#[test]
fn east_asian_gap_spread_counts_consecutive_balanced_spaces() {
    let u = Length::from_units;
    // Consecutive balanced spaces between full-width glyphs widen their own advances (not the gap
    // before a balanced space after Latin): "永  永" has 3 gaps (`永-s1`, `s1-s2`, `s2-永`).
    let mut balanced = line_of("永  永");
    for i in [1, 2] {
        if let Piece::Glyph(g) = &mut balanced.placed[i].piece {
            g.space = crate::text::SpaceKind::Balanced;
        }
    }
    let (_, gap_bal, sp_bal) = east_asian_gap_spread(
        &balanced,
        u(30),
        Some(u(0)),
        crate::text::Faces::EMPTY,
        |_| Length::ZERO,
    );
    assert_eq!((gap_bal.width, sp_bal), (u(10), None));
    // Between Latin letters ("a  b"), only `s1-s2` and `s2-b` spread (2 gaps); `a-s1` stays 0.
    let mut latin_bal = line_of("a  b");
    for i in [1, 2] {
        if let Piece::Glyph(g) = &mut latin_bal.placed[i].piece {
            g.space = crate::text::SpaceKind::Balanced;
        }
    }
    let (a_lb, g_lb, s_lb) = east_asian_gap_spread(
        &latin_bal,
        u(20),
        Some(u(0)),
        crate::text::Faces::EMPTY,
        |_| Length::ZERO,
    );
    assert_eq!(
        (a_lb, g_lb.width, s_lb),
        (AutoSpaceSpread::default(), u(10), None)
    );
    // Mode 15+: a full-width glyph before a stretched space opens a Phase-3 gap (`永|s1`), while
    // `s2|永` does not: "永永  永永" has 3 CJK gaps (`永|永`, `永|s1`, `永|永`) + 2 spaces = 5
    // Phase-3 slots. Space width 10 each -> half-cap = 10; spread = 25 -> remaining = 15 -> 3 per
    // slot -> gap_extra = 3, space_spread = 10 + 3 * 2 = 16.
    // Pre-mode-15: spaces take their target cap in Phase 1, then Phase 3 spreads over all 5 gaps
    // (`永|永`, `永|s1`, `s1|s2`, `s2|永`, `永|永`): remaining 15 -> 3 per gap, space_spread = cap.
    let free_sp = line_of("永永  永永");
    let (_, gap_free15, sp_free15) =
        east_asian_gap_spread(&free_sp, u(25), None, crate::text::Faces::EMPTY, |_| {
            Length::ZERO
        });
    let (_, gap_free14, sp_free14) = east_asian_gap_spread(
        &free_sp,
        u(25),
        Some(u(10)),
        crate::text::Faces::EMPTY,
        |_| Length::ZERO,
    );
    assert_eq!(
        (gap_free15.width, sp_free15, gap_free14.width, sp_free14),
        (u(3), Some(u(16)), u(3), Some(u(10)))
    );
}

#[test]
fn distribute_gap_spread_covers_all_inner_gaps_and_skips_arabic() {
    let u = Length::from_units;
    // Single Latin word: 3 inner character gaps (`A|B`, `B|C`, `C|D`), no spaces.
    let word = line_of("ABCD");
    let (wa, wg, ws) = distribute_gap_spread(&word, (u(30), GapSpreadMode::AllInner), None, |_| {
        Length::ZERO
    });
    assert_eq!(
        (wa, wg.width, ws),
        (AutoSpaceSpread::default(), u(10), None)
    );
    // Multi-word Latin (`ab cd`): 1 space (width 10, half-cap 5) + 4 inner gaps including both
    // sides of the space (`a|b`, `b| `, ` |c`, `c|d`).
    let words = line_of("ab cd");
    // Spread fitting within Phase-1 space cap stays completely in the space.
    let (za, zg, zs) = distribute_gap_spread(&words, (u(5), GapSpreadMode::AllInner), None, |_| {
        Length::ZERO
    });
    assert_eq!(
        (za, zg.width, zs),
        (AutoSpaceSpread::default(), Length::ZERO, None)
    );
    // Beyond cap: mode 15+ caps space at 5 and spreads 20 across all 4 gaps (5 each);
    // pre-mode-15 caps space at supplied cap 10 and spreads 16 across all 4 gaps (4 each).
    let (a15, g15, s15) =
        distribute_gap_spread(&words, (u(25), GapSpreadMode::AllInner), None, |_| {
            Length::ZERO
        });
    let (a14, g14, s14) = distribute_gap_spread(
        &words,
        (u(26), GapSpreadMode::AllInner),
        Some(u(10)),
        |_| Length::ZERO,
    );
    assert_eq!(
        ((a15, g15.width, s15), (a14, g14.width, s14)),
        (
            (AutoSpaceSpread::default(), u(5), Some(u(5))),
            (AutoSpaceSpread::default(), u(4), Some(u(10))),
        )
    );
    // Arabic cursive joins and gaps adjacent to Arabic glyphs are excluded from AllInner so room
    // stays on the space rather than splitting Arabic letters.
    let arabic = line_of("مرحبا بكم");
    let arabic_gaps = (0..arabic.placed.len())
        .filter(|&i| spread_gap_in(&arabic, i, GapSpreadMode::AllInner))
        .count();
    let (aa, ag, asp) =
        distribute_gap_spread(&arabic, (u(100), GapSpreadMode::AllInner), None, |_| {
            Length::ZERO
        });
    assert_eq!(
        (arabic_gaps, (aa, ag.width, asp)),
        (0, (AutoSpaceSpread::default(), Length::ZERO, None))
    );
}

#[test]
fn thai_distribute_spreads_across_clusters_and_skips_zero_advance_marks() {
    use super::line::shift::{has_thai_glyph, thai_distribute_gap_spread};
    let u = Length::from_units;

    // Pure Latin has no Thai glyphs.
    assert!(!has_thai_glyph(&line_of("Hello world")));

    // Thai line with a zero-advance combining mark: `ก` `้` (adv=0) `า` `ข` -> 2 cluster gaps.
    let mut thai = line_of("ก้ า");
    if let Piece::Glyph(g) = &mut thai.placed[1].piece {
        g.advance = Length::ZERO;
    }
    thai.placed[1].advance = Length::ZERO;
    assert!(has_thai_glyph(&thai));
    // Pieces: ก (0), ้ (1, mark), ' ' (2), า (3) -> gaps before ' ' and before า = 2 gaps.
    assert_eq!(
        thai_distribute_gap_spread(&thai, u(20)),
        (u(10), Some(Length::ZERO))
    );
    assert!(!spread_gap_in(&thai, 1, GapSpreadMode::ThaiDistribute));
    assert!(spread_gap_in(&thai, 2, GapSpreadMode::ThaiDistribute));
    assert!(spread_gap_in(&thai, 3, GapSpreadMode::ThaiDistribute));
}

#[test]
fn thai_distribute_trailing_combining_mark_counts_extra_gap_slot() {
    use super::line::shift::thai_distribute_gap_spread;
    let u = Length::from_units;

    // When the final visible glyph is a zero-advance combining mark (e.g. `ต` + `ิ`), Word counts
    // one extra gap slot in the divisor while keeping expansion on the inner cluster gaps only.
    let mut trailing_mark = line_of("กขติ");
    if let Piece::Glyph(g) = &mut trailing_mark.placed[3].piece {
        g.advance = Length::ZERO;
    }
    trailing_mark.placed[3].advance = Length::ZERO;
    assert_eq!(
        thai_distribute_gap_spread(&trailing_mark, u(30)),
        (u(10), Some(Length::ZERO))
    );
    assert!(spread_gap_in(
        &trailing_mark,
        1,
        GapSpreadMode::ThaiDistribute
    ));
    assert!(spread_gap_in(
        &trailing_mark,
        2,
        GapSpreadMode::ThaiDistribute
    ));
    assert!(!spread_gap_in(
        &trailing_mark,
        3,
        GapSpreadMode::ThaiDistribute
    ));

    // A single base glyph followed by a trailing combining mark still has no inner cluster gaps.
    let mut single_cluster = line_of("ติ");
    if let Piece::Glyph(g) = &mut single_cluster.placed[1].piece {
        g.advance = Length::ZERO;
    }
    single_cluster.placed[1].advance = Length::ZERO;
    assert_eq!(
        thai_distribute_gap_spread(&single_cluster, u(30)),
        (Length::ZERO, None)
    );
}

#[test]
fn balanced_stretch_and_shrink_follow_spread_sign() {
    let u = Length::from_units;
    let space_line = |kind| {
        let mut line = line_of("永 a");
        if let Piece::Glyph(g) = &mut line.placed[1].piece {
            g.space = kind;
        }
        line
    };
    let stretch_only = space_line(crate::text::SpaceKind::BalancedStretch);
    let shrink_only = space_line(crate::text::SpaceKind::BalancedShrink);
    let neg = Shift {
        offset: Length::ZERO,
        spread: u(-10),
    };
    let (sa, sg, ssp) = east_asian_gap_spread(
        &shrink_only,
        u(20),
        Some(u(0)),
        crate::text::Faces::EMPTY,
        |_| Length::ZERO,
    );
    assert_eq!(
        (
            crate::lines::stretches(&stretch_only.placed[1].piece),
            crate::lines::shrinks_space(&stretch_only.placed[1].piece),
            crate::lines::stretches(&shrink_only.placed[1].piece),
            crate::lines::shrinks_space(&shrink_only.placed[1].piece),
            (sa, sg.width, ssp),
            neg.space_shares(&stretch_only, MarkShrink::None).per_space,
            neg.space_shares(&shrink_only, MarkShrink::None).per_space,
        ),
        (
            true,
            false,
            false,
            true,
            (AutoSpaceSpread::default(), u(10), None),
            Length::ZERO,
            u(-10),
        )
    );
}

fn gap_island_line(pieces: Vec<crate::lines::Piece>) -> crate::lines::Line {
    use crate::lines::{Line, Piece, Placed};
    let adv = Length::from_units(20);
    let mut x = Length::ZERO;
    let placed = pieces
        .into_iter()
        .map(|piece| {
            let a = if matches!(piece, Piece::Glyph(_)) {
                adv
            } else {
                Length::ZERO
            };
            let p = Placed {
                piece,
                x,
                advance: a,
                leader: None,
                tab: None,
            };
            x += a;
            p
        })
        .collect();
    Line {
        placed,
        end: crate::lines::LineEnd::Wrap,
        ..Line::default()
    }
}

fn gap_island_glyph(
    ch: char,
    space: crate::text::SpaceKind,
    island: crate::text::GapIsland,
) -> crate::lines::Piece {
    let mut g = crate::text::Glyph::plain(crate::text::FaceIndex::nth(0), ch);
    g.advance = Length::from_units(20);
    g.space = space;
    g.gap_island = island;
    crate::lines::Piece::Glyph(g)
}

#[test]
fn east_asian_gap_spread_handles_note_mark_islands_and_inline_edge_spaces() {
    use crate::lines::{Line, Piece};
    use crate::text::{GapIsland, SpaceKind};

    let u = Length::from_units;
    let glyph = gap_island_glyph;
    let make_line = gap_island_line;
    let gap_indices = |line: &Line, mode: GapSpreadMode| -> Vec<usize> {
        (0..line.placed.len())
            .filter(|&i| spread_gap_in(line, i, mode))
            .collect()
    };

    // Touching non-space glyphs: a[1]. -> 2 Phase-3 gaps (before '1' and at Endnote marker).
    let touching = make_line(vec![
        glyph('a', SpaceKind::Free, GapIsland::None),
        glyph(' ', SpaceKind::Free, GapIsland::None),
        glyph('b', SpaceKind::Free, GapIsland::None),
        glyph('1', SpaceKind::Free, GapIsland::NoteMark),
        Piece::Endnote(1),
        glyph('.', SpaceKind::Free, GapIsland::None),
    ]);
    // Adjacent note marks: a[1][2]. -> still 2 outer gaps (no gap between '1' and '2').
    let adjacent = make_line(vec![
        glyph('a', SpaceKind::Free, GapIsland::None),
        glyph('1', SpaceKind::Free, GapIsland::NoteMark),
        Piece::Endnote(1),
        glyph('2', SpaceKind::Free, GapIsland::NoteMark),
        Piece::Endnote(1),
        glyph('.', SpaceKind::Free, GapIsland::None),
    ]);
    // Space-flanked mark: a ' '(InlineEdge) [1] ' '(InlineEdge) b -> 2 gaps, no duplicate after
    // the trailing InlineEdge space, and InlineEdge neither stretches nor shrinks.
    let flanked = make_line(vec![
        glyph('a', SpaceKind::Free, GapIsland::None),
        glyph(' ', SpaceKind::InlineEdge, GapIsland::None),
        glyph('1', SpaceKind::Free, GapIsland::NoteMark),
        Piece::Endnote(1),
        glyph(' ', SpaceKind::InlineEdge, GapIsland::None),
        glyph('b', SpaceKind::Free, GapIsland::None),
    ]);
    // Note mark immediately before CJK glyph: [1]永 -> 1 gap (at Endnote marker, not duplicated at 永).
    let before_cjk = make_line(vec![
        glyph('1', SpaceKind::Free, GapIsland::NoteMark),
        Piece::Endnote(1),
        glyph('永', SpaceKind::Free, GapIsland::None),
    ]);

    let (ta, tg, tsp) =
        east_asian_gap_spread(&touching, u(40), None, crate::text::Faces::EMPTY, |_| {
            Length::ZERO
        });
    assert_eq!(
        (
            gap_indices(&touching, GapSpreadMode::EastAsian),
            (ta, tg.width, tsp),
            gap_indices(&adjacent, GapSpreadMode::EastAsian),
            gap_indices(&before_cjk, GapSpreadMode::EastAsian),
        ),
        (
            vec![3, 4],
            (AutoSpaceSpread::default(), u(10), Some(u(20))),
            vec![1, 4],
            vec![1],
        )
    );
    assert_eq!(
        (
            crate::lines::stretches(&flanked.placed[1].piece),
            crate::lines::shrinks_space(&flanked.placed[1].piece),
            crate::lines::is_space(&flanked.placed[1].piece),
            gap_indices(&flanked, GapSpreadMode::EastAsian),
            gap_indices(&flanked, GapSpreadMode::EastAsianWithSpaces),
        ),
        (false, false, true, vec![2, 3], vec![2, 3])
    );
}

#[test]
fn east_asian_gap_spread_handles_inline_equation_islands() {
    use crate::text::{GapIsland, SpaceKind};

    let glyph = gap_island_glyph;
    let gap_indices = |line: &crate::lines::Line| -> Vec<usize> {
        (0..line.placed.len())
            .filter(|&i| spread_gap_in(line, i, GapSpreadMode::EastAsian))
            .collect()
    };
    // Touching inline equation opens both outer gaps; `BalancedShrink` spaces beside the equation
    // carry their own trailing Phase-3 gap without duplicating a gap at `x | sp_after`.
    let touching_eq = gap_island_line(vec![
        glyph('a', SpaceKind::Free, GapIsland::None),
        glyph(' ', SpaceKind::Free, GapIsland::None),
        glyph('b', SpaceKind::Free, GapIsland::None),
        glyph('x', SpaceKind::Free, GapIsland::Equation),
        glyph('.', SpaceKind::Free, GapIsland::None),
    ]);
    let flanked_eq = gap_island_line(vec![
        glyph('a', SpaceKind::Free, GapIsland::None),
        glyph(' ', SpaceKind::BalancedShrink, GapIsland::None),
        glyph('x', SpaceKind::Free, GapIsland::Equation),
        glyph(' ', SpaceKind::BalancedShrink, GapIsland::None),
        glyph('b', SpaceKind::Free, GapIsland::None),
    ]);
    let right_space_eq = gap_island_line(vec![
        glyph('a', SpaceKind::Free, GapIsland::None),
        glyph('x', SpaceKind::Free, GapIsland::Equation),
        glyph(' ', SpaceKind::BalancedShrink, GapIsland::None),
        glyph('b', SpaceKind::Free, GapIsland::None),
    ]);
    // A footnote mark (`GapIsland::NoteMark`) followed by a `SpaceKind::Balanced` space keeps both
    // the leaving-island gap (`[1] | sp`) and the balanced space's trailing gap (`sp | b`).
    let note_before_balanced = gap_island_line(vec![
        glyph('a', SpaceKind::Free, GapIsland::None),
        glyph('1', SpaceKind::Free, GapIsland::NoteMark),
        glyph(' ', SpaceKind::Balanced, GapIsland::None),
        glyph('b', SpaceKind::Free, GapIsland::None),
    ]);
    assert_eq!(
        (
            gap_indices(&touching_eq),
            gap_indices(&flanked_eq),
            gap_indices(&right_space_eq),
            gap_indices(&note_before_balanced),
        ),
        (vec![3, 4], vec![2, 4], vec![1, 3], vec![1, 2, 3])
    );
}

#[test]
fn east_asian_gap_spread_phase25_lead_applies_only_with_spaces_or_auto_space() {
    use crate::text::{Face, FaceIndex, Faces};

    let u = Length::from_units;
    let faces_vec = [
        Face::for_tests(Length::from_points(36).unwrap()),
        Face::for_tests(Length::from_points(12).unwrap()),
    ];
    let faces = Faces::from_slice(&faces_vec);
    let em36_lead = Length::from_points(36).unwrap().div_toward_zero(64);

    // "a b永." with 1 space (width 10 -> half-cap 5), autoSpaceDE=40 on b->永, and 36pt 永->.:
    // Only 永->. (index 4) has no Phase-2 autoSpace, so lead_total = em36_lead.
    let mut line = line_with_auto_space("a b永.", &[(2, 40)]);
    for (idx, face_i) in [(0, 1), (1, 1), (2, 1), (3, 0), (4, 1)] {
        if let Piece::Glyph(g) = &mut line.placed[idx].piece {
            g.face = FaceIndex::nth(face_i);
        }
    }
    let half_lead = em36_lead.div_toward_zero(2);
    let (_, g_mid, sp_mid) =
        east_asian_gap_spread(&line, u(45) + half_lead, None, faces, |_| Length::ZERO);
    assert_eq!(
        (
            g_mid.width,
            g_mid.before(&line, 3, faces),
            g_mid.before(&line, 4, faces),
            sp_mid,
        ),
        (Length::ZERO, Length::ZERO, half_lead, Some(u(5)))
    );
    let (_, g_p3, sp_p3) =
        east_asian_gap_spread(&line, u(45) + em36_lead + u(300), None, faces, |_| {
            Length::ZERO
        });
    assert_eq!(
        (
            g_p3.width,
            g_p3.before(&line, 3, faces),
            g_p3.before(&line, 4, faces),
            sp_p3,
        ),
        (u(100), u(100), em36_lead + u(100), Some(u(105)))
    );
    // Mode <= 14 (`EastAsianWithSpaces`) skips Phase 2.5 completely.
    let (_, g14, _) =
        east_asian_gap_spread(&line, u(45) + u(300), Some(u(10)), faces, |_| Length::ZERO);
    assert_eq!(
        (g14.lead_taken, g14.lead_total),
        (Length::ZERO, Length::ZERO)
    );
}

#[test]
fn east_asian_gap_spread_skips_phase25_on_pure_cjk() {
    use crate::text::{Face, FaceIndex, Faces};

    let u = Length::from_units;
    let faces_vec = [
        Face::for_tests(Length::from_points(36).unwrap()),
        Face::for_tests(Length::from_points(12).unwrap()),
    ];
    let faces = Faces::from_slice(&faces_vec);

    // Pure-CJK mixed-size line ("永永永", 36pt + 12pt) with zero spaces and zero autoSpace skips
    // Phase 2.5 and spreads equally across all gaps.
    let mut pure_cjk = line_of("永永永");
    for (idx, face_i) in [(0, 0), (1, 1)] {
        if let Piece::Glyph(g) = &mut pure_cjk.placed[idx].piece {
            g.face = FaceIndex::nth(face_i);
        }
    }
    let (_, g_cjk, sp_cjk) =
        east_asian_gap_spread(&pure_cjk, u(100), None, faces, |_| Length::ZERO);
    assert_eq!(
        (
            g_cjk.lead_taken,
            g_cjk.before(&pure_cjk, 1, faces),
            g_cjk.before(&pure_cjk, 2, faces),
            sp_cjk,
        ),
        (Length::ZERO, u(50), u(50), None)
    );
}

#[test]
fn east_asian_gap_spread_opens_cjk_gap_before_stretched_space() {
    use crate::text::{Face, FaceIndex, Faces, SpaceKind};

    let u = Length::from_units;
    let faces_vec = [Face::for_tests(Length::from_points(12).unwrap())];
    let faces = Faces::from_slice(&faces_vec);
    let em12_lead = Length::from_points(12).unwrap().div_toward_zero(64);

    // Mode 15 `永 | ' '` opens a Phase-3 gap (and receives Phase-2.5 lead), while `' ' | 永` does not.
    let mut cjk_sp = line_of("永 a 永");
    for p in &mut cjk_sp.placed {
        if let Piece::Glyph(g) = &mut p.piece {
            g.face = FaceIndex::nth(0);
            if g.ch == ' ' {
                g.space = SpaceKind::Free;
            }
        }
    }
    assert!(spread_gap_in(&cjk_sp, 1, GapSpreadMode::EastAsian));
    assert!(!spread_gap_in(&cjk_sp, 4, GapSpreadMode::EastAsian));
    let (_, g_cs, sp_cs) =
        east_asian_gap_spread(&cjk_sp, u(10) + em12_lead + u(30), None, faces, |_| {
            Length::ZERO
        });
    assert_eq!(
        (
            g_cs.before(&cjk_sp, 1, faces),
            g_cs.before(&cjk_sp, 4, faces),
            sp_cs,
        ),
        (em12_lead + u(10), Length::ZERO, Some(u(30)))
    );
}

#[test]
fn compressed_marks_cap_at_half_em_and_spill_overrun_into_auto_space() {
    let u = Length::from_units;
    let mut line = line_of("永，永1永");
    if let Piece::Glyph(g) = &mut line.placed[1].piece {
        g.advance = u(100);
    }
    if let Piece::Glyph(g) = &mut line.placed[2].piece {
        g.trailing_auto_space = u(25);
    }
    if let Piece::Glyph(g) = &mut line.placed[3].piece {
        g.trailing_auto_space = u(25);
    }
    // Overrun within the comma's 50-unit blank half shrinks only the comma.
    let (shrink, auto, excess) =
        compressed_marks_and_auto_space(&line, u(-30), MarkSides::BlankHalf, false).unwrap();
    assert_eq!(
        (shrink.for_half(u(50)), auto.before(&line, 3), excess),
        (u(-30), Length::ZERO, Length::ZERO)
    );
    // Overrun beyond 50 caps the comma at -50 and spills the remaining -20 into autoSpace.
    let (shrink, auto, excess) =
        compressed_marks_and_auto_space(&line, u(-70), MarkSides::BlankHalf, false).unwrap();
    assert_eq!(
        (
            shrink.for_half(u(50)),
            auto.before(&line, 3),
            auto.before(&line, 4),
            excess
        ),
        (u(-50), u(-10), u(-10), Length::ZERO)
    );
    // Inner shrink capacity is inner blank halves (50) plus half of autoSpace (25) = 75.
    assert_eq!(inner_shrink_capacity(&line, MarkSides::BlankHalf), u(75));
}

#[test]
fn compressed_auto_space_shrinks_without_marks_even_with_stretched_spaces() {
    let u = Length::from_units;
    let mut line = line_of("永1永 a b");
    if let Piece::Glyph(g) = &mut line.placed[0].piece {
        g.trailing_auto_space = u(30);
    }
    if let Piece::Glyph(g) = &mut line.placed[1].piece {
        g.trailing_auto_space = u(30);
    }
    let (shrink, auto, excess) =
        compressed_marks_and_auto_space(&line, u(-20), MarkSides::BlankHalf, false).unwrap();
    assert_eq!(
        (shrink, auto.before(&line, 1), auto.before(&line, 2), excess),
        (MarkShrink::None, u(-10), u(-10), Length::ZERO)
    );
}

fn sized_line(text: &str, advances: &[i64]) -> Line {
    let u = Length::from_units;
    let mut line = line_of(text);
    for (placed, &adv) in line.placed.iter_mut().zip(advances) {
        placed.advance = u(adv);
        if let Piece::Glyph(g) = &mut placed.piece {
            g.advance = u(adv);
        }
    }
    line
}

fn mark_shrinks(line: &Line, shrink: MarkShrink, sides: MarkSides) -> Vec<i64> {
    (0..line.placed.len())
        .map(|i| inner_mark_shrink_before(line, i, shrink, sides).units())
        .collect()
}

#[test]
fn mixed_size_punctuation_uses_floor_before_mode15_and_proportional_from_mode15() {
    let u = Length::from_units;
    let check = |line: &Line, free: i64, proportional: bool, want: &[i64], want_excess: i64| {
        let (shrink, _, excess) =
            compressed_marks_and_auto_space(line, u(free), MarkSides::BlankHalf, proportional)
                .unwrap();
        assert_eq!(
            (mark_shrinks(line, shrink, MarkSides::BlankHalf), excess),
            (want.to_vec(), u(want_excess))
        );
    };

    // 16pt + 14pt commas (halves 80 and 70, cap 150), overrun 50.
    let pair_16_14 = sized_line("永，永，永", &[160, 160, 140, 140, 160]);
    check(&pair_16_14, -50, false, &[0, 0, -30, 0, -20], 0);
    check(&pair_16_14, -50, true, &[0, 0, -27, 0, -24], 0);

    // 16pt + 8pt commas (halves 80 and 40, cap 120), overrun 30: mode <=14 clamps 8pt at 0.
    let pair_16_8 = sized_line("永，永，永", &[160, 160, 80, 80, 160]);
    check(&pair_16_8, -30, false, &[0, 0, -35, 0, 0], 5);
    check(&pair_16_8, -30, true, &[0, 0, -20, 0, -10], 0);

    // 16pt （ (80) + 8pt ， (40) + 12pt ） (60), cap 180, overrun 45.
    let triple = sized_line("永（永，永）永", &[160, 160, 80, 80, 120, 120, 160]);
    check(&triple, -45, false, &[0, -35, 0, 0, 0, 0, -15], 5);
    check(&triple, -45, true, &[0, -20, 0, 0, -10, 0, -15], 0);
}

#[test]
fn mixed_size_punctuation_saturates_into_auto_space_and_shares_centered_end_mode15() {
    let u = Length::from_units;
    // Saturation spilling into autoSpace: each mark gives its own full blank half (-80 and -40).
    let mut with_auto = sized_line("永，永，1永", &[160, 160, 80, 80, 120, 120]);
    if let Piece::Glyph(g) = &mut with_auto.placed[3].piece {
        g.trailing_auto_space = u(30);
    }
    if let Piece::Glyph(g) = &mut with_auto.placed[4].piece {
        g.trailing_auto_space = u(30);
    }
    let (sat, auto, excess) =
        compressed_marks_and_auto_space(&with_auto, u(-140), MarkSides::BlankHalf, false).unwrap();
    assert_eq!(
        (
            mark_shrinks(&with_auto, sat, MarkSides::BlankHalf),
            auto.before(&with_auto, 4),
            auto.before(&with_auto, 5),
            excess
        ),
        (vec![0, 0, -80, 0, -40, 0], u(-10), u(-10), Length::ZERO)
    );

    // Mode 15 centered end mark with mixed sizes: 16pt ， (80) + 8pt ， (40) + end 8pt 。 (q=20).
    let centered = sized_line("永，永，永。", &[160, 160, 80, 80, 80, 80]);
    let (shrink, _, share) = centered_end_mode15(
        &centered,
        u(70),
        MarkSides::Centered,
        CenteredEnd::StaysIn,
        false,
        u(1),
    )
    .unwrap();
    assert_eq!(
        (
            mark_shrinks(&centered, shrink, MarkSides::Centered),
            share.before(5)
        ),
        (vec![0, -20, -20, -10, -10, 0], u(-10))
    );
}

#[test]
fn widens_unjustified_end_mark_room_in_whole_dots_from_the_end() {
    let u = Length::from_units;
    let line = line_of("甲乙丙丁戊，");
    // 6 characters, 15 dots of room -> 15 / 6 = 2 dots every gap, 15 % 6 = 3 -> last 2 gaps +1.
    let share = widen_end_mark_room(&line, u(15), u(1)).unwrap();
    let gaps: Vec<i64> = (1..line.placed.len())
        .map(|i| share.before(i).units())
        .collect();
    assert_eq!(gaps, vec![2, 2, 2, 3, 3]);
    assert_eq!(widen_end_mark_room(&line, Length::ZERO, u(1)), None);
}

#[test]
fn centered_end_mark_mode15_shares_quarters_with_inner_marks() {
    let u = Length::from_units;
    let mut one = line_of("永、永永，");
    for placed in &mut one.placed {
        if let Piece::Glyph(g) = &mut placed.piece {
            g.advance = u(120);
        }
    }
    // quarter = 30; overrun = 50 > 30 with 1 inner mark -> 3 quarters total.
    // StaysIn shares full overrun (-50 / 3 = -17 each quarter, -34 inner mark);
    // Shares lets right quarter hang past margin (-(50 - 30) / 3 = -7 each quarter, -14 inner).
    let (shrink_in, _, share_in) = centered_end_mode15(
        &one,
        u(50),
        MarkSides::Centered,
        CenteredEnd::StaysIn,
        false,
        u(1),
    )
    .unwrap();
    assert_eq!(
        (shrink_in.for_half(u(60)), share_in.before(4)),
        (u(-34), u(-17))
    );
    let (shrink_out, _, share_out) = centered_end_mode15(
        &one,
        u(50),
        MarkSides::Centered,
        CenteredEnd::Shares,
        false,
        u(1),
    )
    .unwrap();
    assert_eq!(
        (shrink_out.for_half(u(60)), share_out.before(4)),
        (u(-14), u(-7))
    );
    // With no inner mark, only the end mark's left quarter takes -(over - quarter).
    let mut none = line_of("永永永永，");
    for placed in &mut none.placed {
        if let Piece::Glyph(g) = &mut placed.piece {
            g.advance = u(120);
        }
    }
    let (shrink_none, _, share_none) = centered_end_mode15(
        &none,
        u(50),
        MarkSides::Centered,
        CenteredEnd::StaysIn,
        false,
        u(1),
    )
    .unwrap();
    assert_eq!(
        (shrink_none, share_none.before(4)),
        (MarkShrink::None, u(-20))
    );
}

#[test]
fn centered_end_mark_mode15_hung_narrows_trailing_gaps() {
    let u = Length::from_units;
    let mut one = line_of("永、永永，");
    for placed in &mut one.placed {
        if let Piece::Glyph(g) = &mut placed.piece {
            g.advance = u(120);
        }
    }
    // When `hung` is true, `-gap` narrows the trailing character gaps in whole dots
    // while also applying `gap` before the mark.
    let (_, _, share_hung) = centered_end_mode15(
        &one,
        u(50),
        MarkSides::Centered,
        CenteredEnd::Shares,
        true,
        u(1),
    )
    .unwrap();
    let hung_gaps: Vec<i64> = (1..one.placed.len())
        .map(|i| share_hung.before(i).units())
        .collect();
    assert_eq!(hung_gaps, vec![-3, -3, -3, -21]);
}

#[test]
fn centered_end_marks_cap_and_spill_into_auto_space() {
    let u = Length::from_units;
    let wide = |text: &str, auto_at: Option<(usize, i64)>| {
        let mut line = line_of(text);
        for placed in &mut line.placed {
            if let Piece::Glyph(g) = &mut placed.piece {
                g.advance = u(120);
            }
        }
        if let Some((idx, gap)) = auto_at
            && let Some(Placed {
                piece: Piece::Glyph(g),
                ..
            }) = line.placed.get_mut(idx)
        {
            g.trailing_auto_space = u(gap);
        }
        line
    };
    let one = wide("永、永永，", None);
    let (shrink_small, _, share_small) = centered_end_mode15(
        &one,
        u(20),
        MarkSides::Centered,
        CenteredEnd::StaysIn,
        false,
        u(1),
    )
    .unwrap();
    assert_eq!(
        (shrink_small.for_half(u(60)), share_small.before(4)),
        (u(-14), u(-7))
    );

    // With autoSpaceDN (30, half = 15): marks_cap = 60 + 30 = 90, StaysIn cap = 105.
    let with_auto = wide("永、1永。", Some((2, 30)));
    let (shrink_spill, auto_spill, share_spill) = centered_end_mode15(
        &with_auto,
        u(100),
        MarkSides::Centered,
        CenteredEnd::StaysIn,
        false,
        u(1),
    )
    .unwrap();
    assert_eq!(
        (
            shrink_spill.for_half(u(60)),
            share_spill.before(4),
            auto_spill.before(&with_auto, 3)
        ),
        (u(-60), u(-30), u(-10))
    );
    let (shrink_hang_q, auto_hang_q, share_hang_q) = centered_end_mode15(
        &with_auto,
        u(114),
        MarkSides::Centered,
        CenteredEnd::StaysIn,
        false,
        u(1),
    )
    .unwrap();
    assert_eq!(
        (
            shrink_hang_q.for_half(u(60)),
            share_hang_q.before(4),
            auto_hang_q.before(&with_auto, 3)
        ),
        (u(-56), u(-28), Length::ZERO)
    );
    // Pre-mode-15 end_mark_share also includes auto_cap in staying_in and spills past marks_cap.
    let (m14_shrink, m14_auto, m14_share) = end_mark_share(
        &with_auto,
        u(126),
        MarkSides::Centered,
        (CenteredEnd::StaysIn, u(1)),
    )
    .unwrap();
    assert_eq!(
        (
            m14_shrink.for_half(u(60)),
            m14_share.before(4),
            m14_auto.before(&with_auto, 3)
        ),
        (u(-60), u(-30), u(-6))
    );
}

#[test]
fn gives_equal_columns_their_exact_width_or_its_whole_twips() {
    use crate::quirks::ColumnWidths;
    // 3,892.5 twips: the exact rule keeps the half, the whole-twip rule drops it.
    let exact = Length::from_units(3_892 * Length::UNITS_PER_TWIP + Length::UNITS_PER_TWIP / 2);
    let width = |rule| {
        let quirks = crate::layout::testing::on_base_with(|p| p.with_variant(rule)).1;
        super::decisions::equal_column_width(&quirks, exact)
    };
    assert_eq!(width(ColumnWidths::Exact), exact);
    assert_eq!(
        width(ColumnWidths::WholeTwips),
        Length::from_units(3_892 * Length::UNITS_PER_TWIP)
    );
}

#[test]
fn a_setup_that_chooses_the_targets_own_variants_gives_the_same_pages() {
    use crate::testing::WordParts as _;
    let bytes = crate::testing::docx(
        "<w:p><w:r><w:t>Two words</w:t></w:r></w:p>\
         <w:p><w:pPr><w:jc w:val=\"both\"/></w:pPr><w:r><w:t>a b c d e f g h</w:t></w:r></w:p>",
    )
    .plain_styles()
    .zip()
    .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    for target in crate::Target::all() {
        let own = (crate::profile::Profile::of(target)
            .unwrap()
            .variants()
            .into_iter())
        .fold(
            crate::profile::Overrides::default(),
            |overrides, (name, variant)| overrides.with_quirk(name, variant),
        );
        let pages = |overrides: crate::profile::Overrides| {
            let options = crate::Options {
                configuration: crate::Configuration::of(target),
                overrides,
                ..crate::Options::default()
            };
            crate::layout(
                &package,
                (&super::testing::Fake, &crate::ArtPictures::new()),
                &options,
            )
            .unwrap()
            .value
        };
        assert_eq!(
            pages(own),
            pages(crate::profile::Overrides::default()),
            "{target:?}"
        );
    }
}

#[test]
fn cuts_a_picture_in_a_frame_by_a_clip_of_the_page_where_word_cuts_it() {
    use f_office_paint::{GroupPlaces, Item};
    // A frame 18 pt high, exactly, at the top of the body holds an inline picture of 72 by 36
    // pt. Where Word cuts an inline picture to the box that holds it, the picture keeps its
    // whole image, with no clip of its own, in a group of the page's items under a clip of the
    // part that shows, the frame's 18 pt; the writer then writes the image whole under that
    // clip. Where it does not, the image stays alone and whole.
    let mut png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    png.extend_from_slice(&20_u32.to_be_bytes());
    png.extend_from_slice(&15_u32.to_be_bytes());
    png.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
    let body = r#"<w:p><w:pPr><w:framePr w:w="2880" w:h="360" w:hRule="exact"/></w:pPr><w:r><w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><wp:inline><wp:extent cx="914400" cy="457200"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="p1"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
    let bytes = crate::testing::docx(body)
        .relationship(crate::testing::DOCUMENT, "p1", "image", "media/p.png")
        .part("word/media/p.png", png)
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let shown = |variant: &str| {
        let options = crate::Options {
            overrides: crate::profile::Overrides::default()
                .with_quirk("InlinePictureClip", variant),
            ..crate::Options::default()
        };
        let list = crate::layout(
            &package,
            (&super::testing::Fake, &crate::ArtPictures::new()),
            &options,
        )
        .unwrap()
        .value;
        list.pages()[0].items().iter().find_map(|item| match item {
            Item::Image(image) => Some((image.clip.is_some(), image.height, None)),
            Item::Group(group) if group.places == GroupPlaces::Page => {
                let [Item::Image(image)] = group.items.as_slice() else {
                    return None;
                };
                let ys: Vec<Length> = group
                    .clip
                    .as_ref()?
                    .commands
                    .iter()
                    .flat_map(f_office_paint::PathCommand::points)
                    .map(|point| point.y)
                    .collect();
                let height = *ys.iter().max()? - *ys.iter().min()?;
                Some((image.clip.is_some(), image.height, Some(height)))
            }
            _ => None,
        })
    };
    let (picture, frame) = (
        Length::from_units(36 * 25_400),
        Length::from_units(18 * 25_400),
    );
    assert_eq!(shown("LineBox"), Some((false, picture, Some(frame))));
    assert_eq!(shown("Unknown"), Some((false, picture, None)));
}

/// A chart part of clustered columns of two series, the first filled 4472C4, whose area has a
/// white fill and a line of 6 pt in 1F4E79.
fn lined_chart_part() -> String {
    use crate::ns::{A, C};
    let line = r#"<c:spPr><a:ln w="9525"><a:solidFill><a:srgbClr val="D9D9D9"/></a:solidFill></a:ln></c:spPr>"#;
    let text = r#"<c:txPr><a:bodyPr/><a:p><a:pPr><a:defRPr sz="900"/></a:pPr></a:p></c:txPr>"#;
    let series = |fill: &str, (first, second): (&str, &str)| {
        format!(
            r#"<c:ser><c:spPr><a:solidFill><a:srgbClr val="{fill}"/></a:solidFill></c:spPr><c:val><c:numRef><c:numCache><c:ptCount val="2"/><c:pt idx="0"><c:v>{first}</c:v></c:pt><c:pt idx="1"><c:v>{second}</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>"#
        )
    };
    format!(
        r#"<c:chartSpace xmlns:c="{C}" xmlns:a="{A}"><c:chart><c:title><c:txPr><a:bodyPr/><a:p><a:pPr><a:defRPr sz="1400"/></a:pPr></a:p></c:txPr></c:title><c:autoTitleDeleted val="0"/><c:plotArea><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/>{}{}<c:gapWidth val="219"/><c:overlap val="-27"/></c:barChart><c:catAx><c:delete val="0"/>{line}{text}</c:catAx><c:valAx><c:delete val="0"/><c:majorGridlines>{line}</c:majorGridlines>{text}</c:valAx></c:plotArea><c:legend><c:legendPos val="b"/>{text}</c:legend></c:chart><c:spPr><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill><a:ln w="76200"><a:solidFill><a:srgbClr val="1F4E79"/></a:solidFill></a:ln></c:spPr></c:chartSpace>"#,
        series("4472C4", ("4.3", "2.5")),
        series("ED7D31", ("2.4", "4.4")),
    )
}

/// The colors of the paths and rectangles of `items` in the order of painting, those of a
/// group's items in the group's place.
fn painted_colors(items: &[f_office_paint::Item]) -> Vec<f_office_paint::Rgb> {
    use f_office_paint::Item;
    items
        .iter()
        .flat_map(|item| match item {
            Item::Path(path) => vec![path.color],
            Item::Rect(rect) => vec![rect.color],
            Item::Group(group) => painted_colors(&group.items),
            _ => Vec::new(),
        })
        .collect()
}

/// The top of the clip of `group`, or `None` for a group without a clip.
fn clip_top(group: &f_office_paint::Group) -> Option<Length> {
    group
        .clip
        .as_ref()?
        .commands
        .iter()
        .flat_map(f_office_paint::PathCommand::points)
        .map(|point| point.y)
        .min()
}

#[test]
fn cuts_an_inline_chart_to_its_line_and_paints_its_area_line_last_where_word_does() {
    use crate::ns::{A, C, WP};
    use f_office_paint::{GroupPlaces, Item, Rgb};
    // An inline chart of 216 by 144 pt in a paragraph of lines exactly 18 pt high, at the top
    // of the body, 72 pt down the page, reaches above the page. Where Word cuts an inline chart
    // to its line's box and paints its area's line last, the chart's items lie in one group of
    // the page's items under a clip from the line's top, the area's line last. Where it does
    // not, the chart's items lie on the page, whole, the area's line before the columns.
    let body = format!(
        r#"<w:p><w:pPr><w:spacing w:line="360" w:lineRule="exact"/></w:pPr><w:r><w:drawing xmlns:wp="{WP}" xmlns:a="{A}" xmlns:c="{C}"><wp:inline><wp:extent cx="2743200" cy="1828800"/><a:graphic><a:graphicData><c:chart r:id="c1"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
    );
    let bytes = crate::testing::docx(&body)
        .relationship(crate::testing::DOCUMENT, "c1", "chart", "charts/chart1.xml")
        .part("word/charts/chart1.xml", lined_chart_part())
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let items = |line: &str, clip: &str| {
        let options = crate::Options {
            overrides: crate::profile::Overrides::default()
                .with_quirk("ChartAreaLine", line)
                .with_quirk("InlineChartClip", clip),
            ..crate::Options::default()
        };
        let list = crate::layout(
            &package,
            (&super::testing::Fake, &crate::ArtPictures::new()),
            &options,
        )
        .unwrap()
        .value;
        list.pages()[0].items().to_vec()
    };
    let page_group = |items: &[Item]| {
        items.iter().find_map(|item| match item {
            Item::Group(group) if group.places == GroupPlaces::Page => Some(group.clone()),
            _ => None,
        })
    };
    let area_line = Rgb {
        r: 0x1F,
        g: 0x4E,
        b: 0x79,
    };
    let column = Rgb {
        r: 0x44,
        g: 0x72,
        b: 0xC4,
    };
    let cut = page_group(&items("Last", "LineBox")).expect("the chart in a group of the page");
    assert_eq!(clip_top(&cut), Length::from_points(72), "{:?}", cut.clip);
    let colors = painted_colors(&cut.items);
    assert!(colors.contains(&column), "{colors:?}");
    assert_eq!(colors.last(), Some(&area_line));
    let whole = items("WithFill", "Whole");
    assert_eq!(page_group(&whole), None);
    let colors = painted_colors(&whole);
    let first = |color: Rgb| colors.iter().position(|painted| *painted == color);
    assert!(first(area_line) < first(column), "{colors:?}");
    assert!(first(column).is_some(), "{colors:?}");
}

#[test]
fn clips_an_inline_picture_at_the_neighboring_column_gutter_midpoint() {
    use f_office_paint::{GroupPlaces, Item};
    // Two equal 216 pt columns on a Letter page with 1 in margins and a 36 pt gutter: col 1
    // spans 72..288 pt, col 2 spans 324..540 pt, and the gutter midpoint lies at 306 pt.
    // Col 1 holds an inline picture at 18..338 pt (-54 pt indent, 320 pt wide) and col 2 holds
    // one at 270..540 pt (-54 pt indent, 270 pt wide). Under `InlinePictureClip::LineBox`, col 1
    // clips on the right at 306 pt (leaving the left margin overhang at 18 pt unclipped) and
    // col 2 clips on the left at 306 pt.
    let mut png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    png.extend_from_slice(&20_u32.to_be_bytes());
    png.extend_from_slice(&15_u32.to_be_bytes());
    png.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
    let pic = |cx: u32| {
        format!(
            r#"<w:p><w:pPr><w:ind w:left="-1080"/></w:pPr><w:r><w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><wp:inline><wp:extent cx="{cx}" cy="457200"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="p1"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
        )
    };
    let body = format!(
        r#"{}<w:p><w:r><w:br w:type="column"/></w:r></w:p>{}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/><w:cols w:num="2" w:space="720"/></w:sectPr>"#,
        pic(320 * 12_700),
        pic(270 * 12_700),
    );
    let bytes = crate::testing::docx(&body)
        .relationship(crate::testing::DOCUMENT, "p1", "image", "media/p.png")
        .part("word/media/p.png", png)
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let clips = |variant: &str| -> Vec<Option<(Length, Length)>> {
        let options = crate::Options {
            overrides: crate::profile::Overrides::default()
                .with_quirk("InlinePictureClip", variant),
            ..crate::Options::default()
        };
        let list = crate::layout(
            &package,
            (&super::testing::Fake, &crate::ArtPictures::new()),
            &options,
        )
        .unwrap()
        .value;
        list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Image(_) => Some(None),
                Item::Group(group) if group.places == GroupPlaces::Page => {
                    let xs: Vec<Length> = group
                        .clip
                        .as_ref()?
                        .commands
                        .iter()
                        .flat_map(f_office_paint::PathCommand::points)
                        .map(|point| point.x)
                        .collect();
                    Some(Some((*xs.iter().min()?, *xs.iter().max()?)))
                }
                _ => None,
            })
            .collect()
    };
    let pt = |n: i64| Length::from_units(n * 25_400);
    assert_eq!(
        clips("LineBox"),
        vec![Some((pt(18), pt(306))), Some((pt(306), pt(540)))]
    );
    assert_eq!(clips("Unknown"), vec![None, None]);

    // When column 2 stays empty, column 1's inline picture is NOT clipped at the gutter.
    let single_filled = format!(
        r#"{}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/><w:cols w:num="2" w:space="720"/></w:sectPr>"#,
        pic(270 * 12_700),
    );
    let empty_col2_bytes = crate::testing::docx(&single_filled)
        .relationship(crate::testing::DOCUMENT, "p1", "image", "media/p.png")
        .part("word/media/p.png", b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x14\x00\x00\x00\x0f\x08\x02\x00\x00\x00\x00\x00\x00\x00".to_vec())
        .zip()
        .unwrap();
    let empty_pkg =
        f_office_opc::Package::open(&empty_col2_bytes, &f_office_opc::Limits::default()).unwrap();
    let options = crate::Options {
        overrides: crate::profile::Overrides::default().with_quirk("InlinePictureClip", "LineBox"),
        ..crate::Options::default()
    };
    let empty_list = crate::layout(
        &empty_pkg,
        (&super::testing::Fake, &crate::ArtPictures::new()),
        &options,
    )
    .unwrap()
    .value;
    assert!(
        empty_list.pages()[0]
            .items()
            .iter()
            .any(|item| matches!(item, Item::Image(_)))
    );
}

#[test]
fn places_inline_vml_picture_at_object_alone_baseline_without_shape_drop() {
    use f_office_paint::Item;
    let vml_top = |line: i64| {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:line="{line}" w:lineRule="auto" w:after="0"/></w:pPr><w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office"><v:shape style="width:16pt;height:8pt"><v:imagedata xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:id="p1" o:title=""/></v:shape></w:pict></w:r></w:p>"#
        );
        let bytes = crate::testing::docx(&body)
            .relationship(crate::testing::DOCUMENT, "p1", "image", "media/p.png")
            .part(
                "word/media/p.png",
                b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x14\x00\x00\x00\x0f\x08\x02\x00\x00\x00\x00\x00\x00\x00".to_vec(),
            )
            .zip()
            .unwrap();
        let pkg = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
        let list = crate::layout(
            &pkg,
            (&super::testing::Fake, &crate::ArtPictures::new()),
            &crate::Options::default(),
        )
        .unwrap()
        .value;
        list.pages()[0]
            .items()
            .iter()
            .find_map(|item| match item {
                Item::Image(image) => Some(image.y),
                _ => None,
            })
            .expect("inline VML picture drawn")
    };
    let single = vml_top(240);
    assert_eq!(vml_top(276), single);
    assert_eq!(vml_top(360), single);
    assert_eq!(vml_top(480), single);
    assert!(vml_top(180) < single);
}

#[test]
fn shifts_inline_vml_picture_on_vert_align_without_moving_next_line() {
    use f_office_paint::Item;
    let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x14\x00\x00\x00\x0f\x08\x02\x00\x00\x00\x00\x00\x00\x00".to_vec();
    let measure = |rpr: &str, item: &str| -> (Length, Length) {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:sz w:val="36"/>{rpr}</w:rPr>{item}</w:r></w:p><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:t>N</w:t></w:r></w:p>"#
        );
        let bytes = crate::testing::docx(&body)
            .relationship(crate::testing::DOCUMENT, "p1", "image", "media/p.png")
            .part("word/media/p.png", png.clone())
            .zip()
            .unwrap();
        let pkg = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
        let list = crate::layout(
            &pkg,
            (&super::testing::Fake, &crate::ArtPictures::new()),
            &crate::Options::default(),
        )
        .unwrap()
        .value;
        let items = list.pages()[0].items();
        let img_y = items
            .iter()
            .find_map(|i| match i {
                Item::Image(img) => Some(img.y),
                _ => None,
            })
            .expect("image drawn");
        let next_y = items
            .iter()
            .find_map(|i| match i {
                Item::Glyphs(g) => g.glyphs.first().map(|glyph| glyph.y),
                _ => None,
            })
            .expect("following line drawn");
        (img_y, next_y)
    };
    let vml = r#"<w:object><v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="width:20pt;height:30pt"><v:imagedata xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:id="p1"/></v:shape></w:object>"#;
    let dml = r#"<w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><wp:inline><wp:extent cx="254000" cy="381000"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="p1"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing>"#;
    let (vml_base, vml_next) = measure("", vml);
    let (vml_lowered, lowered_next) = measure(r#"<w:vertAlign w:val="subscript"/>"#, vml);
    let (vml_raised, raised_next) = measure(r#"<w:vertAlign w:val="superscript"/>"#, vml);
    assert!(
        vml_lowered > vml_base,
        "subscript lowers inline VML picture"
    );
    assert!(
        vml_raised < vml_base,
        "superscript raises inline VML picture"
    );
    assert_eq!(lowered_next, vml_next, "subscript keeps line height");
    assert_eq!(raised_next, vml_next, "superscript keeps line height");

    let (dml_base, _) = measure("", dml);
    let (dml_lowered, _) = measure(r#"<w:vertAlign w:val="subscript"/>"#, dml);
    let (dml_raised, _) = measure(r#"<w:vertAlign w:val="superscript"/>"#, dml);
    assert_eq!(
        dml_lowered, dml_base,
        "DrawingML wp:inline ignores subscript"
    );
    assert_eq!(
        dml_raised, dml_base,
        "DrawingML wp:inline ignores superscript"
    );
}

#[test]
fn snaps_inline_picture_line_clip_edges_to_device_dots() {
    use f_office_paint::{GroupPlaces, Item};
    // At 600 DPI (1 dot = 0.12 pt = 2.4 twips), a 72 pt picture following a 12 pt line with
    // 1 twip (0.05 pt) space before occupies y = 84.05..156.05 pt inside a line band of
    // 84.00..156.05 pt. Snapping the line band bottom to 600 DPI gives 156.00 pt (1300 dots),
    // clipping 0.05 pt off the bottom under `InlinePictureClip::LineBox`. With 2 twips (0.10 pt)
    // space before, the line band bottom 156.10 pt snaps up to 156.12 pt (1301 dots) and leaves
    // the picture unclipped.
    let mut png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    png.extend_from_slice(&20_u32.to_be_bytes());
    png.extend_from_slice(&20_u32.to_be_bytes());
    png.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
    let clip_y_bounds = |before_twips: u32, variant: &str| -> Option<(Length, Length)> {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>x</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before="{before_twips}" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><wp:inline><wp:extent cx="914400" cy="914400"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="p1"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#
        );
        let bytes = crate::testing::docx(&body)
            .relationship(crate::testing::DOCUMENT, "p1", "image", "media/p.png")
            .part("word/media/p.png", png.clone())
            .zip()
            .unwrap();
        let package =
            f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
        let mut options = crate::Options::default();
        options.configuration.printer.dots_per_inch = std::num::NonZeroU32::new(600);
        options.overrides =
            crate::profile::Overrides::default().with_quirk("InlinePictureClip", variant);
        let list = crate::layout(
            &package,
            (&super::testing::Fake, &crate::ArtPictures::new()),
            &options,
        )
        .unwrap()
        .value;
        list.pages()[0].items().iter().find_map(|item| match item {
            Item::Group(group) if group.places == GroupPlaces::Page => {
                let ys: Vec<Length> = group
                    .clip
                    .as_ref()?
                    .commands
                    .iter()
                    .flat_map(f_office_paint::PathCommand::points)
                    .map(|point| point.y)
                    .collect();
                Some((*ys.iter().min()?, *ys.iter().max()?))
            }
            _ => None,
        })
    };
    let pt_hundredths = |h: i64| Length::from_units(h * 254);
    assert_eq!(
        clip_y_bounds(1, "LineBox"),
        Some((pt_hundredths(8405), pt_hundredths(15600)))
    );
    assert_eq!(clip_y_bounds(1, "Unknown"), None);
    assert_eq!(clip_y_bounds(2, "LineBox"), None);
}

/// The signature and header of a PNG file of 20 by 20 pixels: enough for the layout to read the
/// picture's size.
const PNG_20_PIXELS: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0,
    20, 0, 0, 0, 20, 8, 2, 0, 0, 0, 0, 0, 0, 0,
];

/// The display list of a document whose body is `body` on a Letter page with margins of 1 in,
/// with the relationship `p1` to the PNG file [`PNG_20_PIXELS`], laid out with `options`.
fn layout_with_picture(body: &str, options: &crate::Options) -> f_office_paint::DisplayList {
    let xml = format!(
        r#"{body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#
    );
    let bytes = crate::testing::docx(&xml)
        .relationship(crate::testing::DOCUMENT, "p1", "image", "media/p.png")
        .part("word/media/p.png", PNG_20_PIXELS.to_vec())
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    crate::layout(
        &package,
        (&super::testing::Fake, &crate::ArtPictures::new()),
        options,
    )
    .unwrap()
    .value
}

/// A run with a DrawingML picture in line, 1 in wide and `cy_emu` EMUs high, of the picture of
/// the relationship `p1`.
fn drawingml_picture_run(cy_emu: u32) -> String {
    format!(
        r#"<w:r><w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><wp:inline><wp:extent cx="914400" cy="{cy_emu}"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="p1"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    )
}

#[test]
fn clips_inline_pictures_to_paragraph_band_with_borders_and_to_cell_box_in_tables() {
    use f_office_paint::{GroupPlaces, Item};

    let pic = drawingml_picture_run;
    let page_clip_ys = |body: &str| -> Vec<(Length, Length)> {
        let mut options = crate::Options::default();
        options.configuration.printer.dots_per_inch = std::num::NonZeroU32::new(600);
        options.overrides =
            crate::profile::Overrides::default().with_quirk("InlinePictureClip", "LineBox");
        let list = layout_with_picture(body, &options);
        list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Group(group) if group.places == GroupPlaces::Page => {
                    let ys: Vec<Length> = group
                        .clip
                        .as_ref()?
                        .commands
                        .iter()
                        .flat_map(f_office_paint::PathCommand::points)
                        .map(|point| point.y)
                        .collect();
                    Some((*ys.iter().min()?, *ys.iter().max()?))
                }
                _ => None,
            })
            .collect()
    };
    let pt_hundredths = |h: i64| Length::from_units(h * 254);

    // 1. Multi-line exact-spaced body paragraph clips line 2's picture at paragraph top (72 pt),
    // not line 2's top (92 pt).
    let exact_cont = format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="400" w:lineRule="exact"/></w:pPr>{}<w:r><w:br/></w:r>{}</w:p>"#,
        pic(244 * 635),
        pic(1440 * 635)
    );
    assert_eq!(
        page_clip_ys(&exact_cont),
        vec![(pt_hundredths(7200), pt_hundredths(10800))]
    );

    // 2. Top paragraph border space keeps an off-dot picture top (92.60 pt) unclipped.
    let top_border = format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="242" w:lineRule="exact"/></w:pPr><w:r><w:t>x</w:t></w:r></w:p><w:p><w:pPr><w:pBdr><w:top w:val="single" w:sz="4" w:space="8" w:color="000000"/></w:pBdr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr>{}</w:p>"#,
        pic(1440 * 635)
    );
    assert_eq!(page_clip_ys(&top_border), Vec::new());

    // 3. Multi-paragraph table cell does not clip para 1's off-dot bottom (144.05 pt) to 144.00 pt;
    // only the cell box clip surrounds it.
    let cell_body = format!(
        concat!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="4320" w:type="dxa"/><w:tblLayout w:type="fixed"/>"#,
            r#"<w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="0" w:type="dxa"/>"#,
            r#"<w:bottom w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr>"#,
            r#"<w:tblGrid><w:gridCol w:w="4320"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4320" w:type="dxa"/></w:tcPr>"#,
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr>{}</w:p>"#,
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:t>Below</w:t></w:r></w:p>"#,
            r#"</w:tc></w:tr></w:tbl>"#
        ),
        pic(1441 * 635)
    );
    let cell_clips = page_clip_ys(&cell_body);
    assert_eq!(cell_clips.len(), 1);
    assert!(cell_clips[0].1 > pt_hundredths(14500));

    // 4. Centered / right-tabbed multi-line paragraphs (whose measurement pass calls
    // `PageItems::cut` inside `emit_for_line`) keep line 0's band in the paragraph band.
    let tabbed = format!(
        r#"<w:p><w:pPr><w:tabs><w:tab w:val="right" w:pos="8640"/></w:tabs><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr>{}<w:r><w:tab/></w:r><w:r><w:tab/></w:r></w:p>"#,
        pic(1440 * 635)
    );
    assert_eq!(page_clip_ys(&tabbed), Vec::new());
}

#[test]
fn cuts_no_inline_vml_picture_at_its_line_its_frame_or_its_cell() {
    use f_office_paint::Item;

    // Whether each picture of the page lies under a clip, of its own or of a group around it.
    fn clipped(items: &[Item], under: bool, found: &mut Vec<bool>) {
        for item in items {
            match item {
                Item::Image(image) => found.push(under || image.clip.is_some()),
                Item::Group(group) => clipped(&group.items, under || group.clip.is_some(), found),
                _ => {}
            }
        }
    }

    // A picture 1 in square, in a line of exactly 20 pt that it reaches far above.
    let drawingml = drawingml_picture_run(914_400);
    let shape = r#"<v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="width:72pt;height:72pt"><v:imagedata r:id="p1"/></v:shape>"#;
    let vml = format!("<w:r><w:pict>{shape}</w:pict></w:r>");
    let ole = format!("<w:r><w:object>{shape}</w:object></w:r>");
    let exact =
        r#"<w:pPr><w:spacing w:before="0" w:after="0" w:line="400" w:lineRule="exact"/></w:pPr>"#;
    let framed = r#"<w:pPr><w:framePr w:w="4320" w:h="2880" w:hRule="exact" w:wrap="around" w:hAnchor="page" w:vAnchor="page" w:x="6120" w:y="1440"/><w:spacing w:before="0" w:after="0" w:line="400" w:lineRule="exact"/></w:pPr>"#;
    let cell = |run: &str| {
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="4320" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="4320"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4320" w:type="dxa"/></w:tcPr><w:p>{exact}{run}</w:p></w:tc></w:tr></w:tbl>"#
        )
    };
    let pictures_clipped = |body: &str| -> Vec<bool> {
        let options = crate::Options {
            overrides: crate::profile::Overrides::default()
                .with_quirk("InlinePictureClip", "LineBox")
                .with_quirk("CellClip", "InsideLines"),
            ..crate::Options::default()
        };
        let list = layout_with_picture(
            &format!("{body}<w:p><w:r><w:t>D</w:t></w:r></w:p>"),
            &options,
        );
        let mut found = Vec::new();
        clipped(list.pages()[0].items(), false, &mut found);
        found
    };

    // The DrawingML picture is cut at its line, its frame and its cell.
    assert_eq!(
        pictures_clipped(&format!("<w:p>{exact}{drawingml}</w:p>")),
        [true]
    );
    assert_eq!(
        pictures_clipped(&format!("<w:p>{framed}{drawingml}</w:p>")),
        [true]
    );
    assert_eq!(pictures_clipped(&cell(&drawingml)), [true]);
    // A VML picture and the picture of an OLE object show whole in each of these places.
    for run in [&vml, &ole] {
        assert_eq!(
            pictures_clipped(&format!("<w:p>{exact}{run}</w:p>")),
            [false]
        );
        assert_eq!(
            pictures_clipped(&format!("<w:p>{framed}{run}</w:p>")),
            [false]
        );
        assert_eq!(pictures_clipped(&cell(run)), [false]);
    }
}

#[test]
fn truncates_wp_extent_to_whole_twips_for_inline_and_anchor_placement() {
    use f_office_paint::Item;
    let pic = |cx: u32, cy: u32| {
        format!(
            r#"<w:r><w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><wp:inline><wp:extent cx="{cx}" cy="{cy}"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="p1"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
        )
    };
    let anchor = |cx: u32, cy: u32| {
        format!(
            r#"<w:r><w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="0" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="margin"><wp:align>right</wp:align></wp:positionH><wp:positionV relativeFrom="margin"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="{cx}" cy="{cy}"/><wp:wrapNone/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="p1"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r>"#
        )
    };
    // `cx = 1440 * 635 + 500` (1440.79 twips) truncates toward zero to 1440 twips (72 pt) for both
    // inline advance (second picture starts at 72 + 72 = 144 pt) and right-aligned floating
    // placement (540 - 72 = 468 pt), while preserving raw EMU aspect fitting in `Picture::read`.
    let body = format!(
        "<w:p>{}{}{}</w:p>",
        pic(1440 * 635 + 500, 1440 * 635),
        pic(1440 * 635, 1440 * 635),
        anchor(1440 * 635 + 500, 1440 * 635 + 500),
    );
    let list = layout_with_picture(&body, &crate::Options::default());
    let xs: Vec<Length> = list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Image(image) => Some(image.x),
            _ => None,
        })
        .collect();
    let pt = |n: i64| Length::from_units(n * 25_400);
    assert_eq!(xs, vec![pt(72), pt(144), pt(468)]);
}

#[test]
fn places_an_overfull_right_to_left_line_from_its_start_side_where_the_target_says_so() {
    use f_office_paint::Item;
    let mut png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    png.extend_from_slice(&20_u32.to_be_bytes());
    png.extend_from_slice(&20_u32.to_be_bytes());
    png.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
    // A picture 488 pt wide in a paragraph of a Letter page with margins of 1 inch, whose line
    // runs from 72 pt to 540 pt: 20 pt wider than the line.
    let paragraph = |properties: &str| {
        format!(
            r#"<w:p><w:pPr>{properties}</w:pPr><w:r><w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><wp:inline><wp:extent cx="{cx}" cy="127000"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="p1"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
            cx = 488 * 12_700
        )
    };
    let paragraphs = [
        "<w:bidi/>",
        r#"<w:bidi/><w:jc w:val="center"/>"#,
        r#"<w:bidi/><w:jc w:val="right"/>"#,
        r#"<w:bidi/><w:jc w:val="both"/>"#,
        r#"<w:jc w:val="center"/>"#,
    ];
    let body = format!(
        r#"{}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#,
        paragraphs.map(paragraph).concat()
    );
    let bytes = crate::testing::docx(&body)
        .relationship(crate::testing::DOCUMENT, "p1", "image", "media/p.png")
        .part("word/media/p.png", png)
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let pt = |n: i64| Length::from_units(n * 25_400);
    for target in crate::Target::all() {
        let lefts = |variant: &str| -> Vec<Length> {
            let options = crate::Options {
                configuration: crate::Configuration::of(target),
                overrides: crate::profile::Overrides::default()
                    .with_quirk("OverfullLineSide", variant),
                ..crate::Options::default()
            };
            let list = crate::layout(
                &package,
                (&super::testing::Fake, &crate::ArtPictures::new()),
                &options,
            )
            .unwrap()
            .value;
            list.pages()[0]
                .items()
                .iter()
                .filter_map(|item| match item {
                    Item::Image(image) => Some(image.x),
                    _ => None,
                })
                .collect()
        };
        // From the start side, each right-to-left picture ends at the line's right edge, 540
        // pt, whatever the alignment; the left-to-right picture starts at the line's left edge.
        assert_eq!(lefts("StartSide"), [pt(52), pt(52), pt(52), pt(52), pt(72)]);
        // From the left edge, the pictures that are not centered start at the line's left
        // edge; a centered line takes its place by the target's rules of centered lines.
        let left_edge = lefts("LeftEdge");
        assert_eq!(
            [left_edge[0], left_edge[2], left_edge[3], left_edge[4]],
            [pt(72); 4]
        );
    }
}

#[test]
fn writes_the_spaces_at_the_end_of_a_right_to_left_line_at_its_left_where_the_target_says_so() {
    use f_office_paint::{Page, Painted};
    // A right-to-left paragraph of two Hebrew words and two spaces at its end, in one run.
    let body = r#"<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t xml:space="preserve">אבג דהו  </w:t></w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#;
    let bytes = crate::testing::docx(body).zip().unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let mut moved = 0;
    for target in crate::Target::all() {
        // How many painted spaces lie left of every letter, and the painted letters' places.
        let spaces_at_left = |variant: &str| -> (usize, Vec<Length>) {
            let options = crate::Options {
                configuration: crate::Configuration::of(target),
                overrides: crate::profile::Overrides::default()
                    .with_quirk("RightToLeftEndSpaceObject", variant),
                ..crate::Options::default()
            };
            let list = crate::layout(
                &package,
                (&super::testing::Fake, &crate::ArtPictures::new()),
                &options,
            )
            .unwrap()
            .value;
            let glyphs: Vec<(bool, Length)> = list
                .pages()
                .iter()
                .flat_map(Page::painted)
                .filter_map(|item| match item {
                    Painted::Glyphs(run) => Some(run),
                    _ => None,
                })
                .flat_map(|run| {
                    run.glyphs
                        .iter()
                        .map(|glyph| (run.glyph_text(glyph) == Some(" "), glyph.x))
                })
                .collect();
            let letters: Vec<Length> = glyphs.iter().filter(|g| !g.0).map(|g| g.1).collect();
            let leftmost = letters.iter().copied().min().unwrap();
            let spaces = glyphs.iter().filter(|g| g.0 && g.1 < leftmost).count();
            (spaces, letters)
        };
        let (after_line, letters) = spaces_at_left("AfterLine");
        let (leftmost_object, moved_letters) = spaces_at_left("LeftmostObject");
        // After the line, no space lies left of the letters; in the leftmost object, the two
        // spaces at the end do where the device steps by whole dots, and no letter moves.
        assert_eq!(after_line, 0, "{target:?}");
        assert_eq!(moved_letters, letters, "{target:?}");
        assert!([0, 2].contains(&leftmost_object), "{target:?}");
        moved += usize::from(leftmost_object == 2);
    }
    assert!(moved > 0);
}

#[test]
fn writes_the_end_space_of_each_stretched_right_to_left_line_of_a_paragraph_at_one_place() {
    use f_office_paint::{Page, Painted};
    // A justified right-to-left paragraph of Hebrew words of different lengths, one space
    // between words, in one run, whose lines that do not end it stretch their spaces.
    let words: Vec<&str> = ["אב", "גדהו", "זחט", "יכלמנ", "סע", "פצקר"]
        .iter()
        .cycle()
        .take(90)
        .copied()
        .collect();
    let text = words.join(" ");
    let body = format!(
        r#"<w:p><w:pPr><w:bidi/><w:jc w:val="both"/><w:ind w:right="5"/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1443"/></w:sectPr>"#
    );
    let bytes = crate::testing::docx(&body).zip().unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let mut moved = 0;
    for target in crate::Target::all() {
        // For each line, from the top, the place of the leftmost space that lies left of every
        // letter of the line, if one does.
        let end_spaces = |variant: &str| -> Vec<Option<Length>> {
            let options = crate::Options {
                configuration: crate::Configuration::of(target),
                overrides: crate::profile::Overrides::default()
                    .with_quirk("RightToLeftEndSpaceObject", variant),
                ..crate::Options::default()
            };
            let list = crate::layout(
                &package,
                (&super::testing::Fake, &crate::ArtPictures::new()),
                &options,
            )
            .unwrap()
            .value;
            let mut lines: std::collections::BTreeMap<Length, Vec<(bool, Length)>> =
                std::collections::BTreeMap::new();
            for run in list
                .pages()
                .iter()
                .flat_map(Page::painted)
                .filter_map(|item| match item {
                    Painted::Glyphs(run) => Some(run),
                    _ => None,
                })
            {
                for glyph in &run.glyphs {
                    let space = run.glyph_text(glyph) == Some(" ");
                    lines.entry(glyph.y).or_default().push((space, glyph.x));
                }
            }
            lines
                .values()
                .map(|glyphs| {
                    let leftmost = glyphs.iter().filter(|g| !g.0).map(|g| g.1).min()?;
                    glyphs
                        .iter()
                        .filter(|g| g.0 && g.1 < leftmost)
                        .map(|g| g.1)
                        .min()
                })
                .collect()
        };
        let after_line = end_spaces("AfterLine");
        let leftmost_object = end_spaces("LeftmostObject");
        // After the line, no space lies left of the letters. In the leftmost object, each line
        // that stretches puts its end space at the one place that the paragraph's left edge
        // gives, whatever the words before it, where the device steps by whole dots.
        assert!(after_line.iter().all(Option::is_none), "{target:?}");
        let stretched = leftmost_object
            .split_last()
            .map_or(&[][..], |(_, lines)| lines);
        if stretched.iter().all(Option::is_none) {
            continue;
        }
        assert!(stretched.len() >= 2, "{target:?}");
        let first = stretched.first().copied().flatten();
        assert!(first.is_some(), "{target:?}");
        assert!(stretched.iter().all(|place| *place == first), "{target:?}");
        moved += 1;
    }
    assert!(moved > 0);
}

#[test]
fn draws_an_inline_vml_picture_that_takes_a_scaled_size_on_the_device_s_dots() {
    use f_office_paint::Item;
    // A picture 80 by 20.2 pt in a `w:pict` at the start of the body, of an image 20 by 15
    // pixels at 96 an inch: 15 by 11.25 pt. Where it scales its image's natural size, it takes
    // 5.333 and 1.796 of it, 79.995 by 20.205 pt, and its image lies on whole dots of the
    // target's device, each edge in the nearest twip; where it keeps its CSS size, the image
    // keeps that size, which is no whole number of dots of 0.12 or 0.24 pt.
    let mut png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    png.extend_from_slice(&20_u32.to_be_bytes());
    png.extend_from_slice(&15_u32.to_be_bytes());
    png.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
    let pict = r#"<w:p><w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="width:80pt;height:20.2pt"><v:imagedata r:id="p1"/></v:shape></w:pict></w:r></w:p>"#;
    let bytes = crate::testing::docx(pict)
        .relationship(crate::testing::DOCUMENT, "p1", "image", "media/p.png")
        .part("word/media/p.png", png)
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let twip = Length::UNITS_PER_TWIP;
    for target in crate::Target::all() {
        let dot = crate::profile::Profile::of(target)
            .unwrap()
            .device_dot()
            .units();
        let image = |room: &str| {
            let options = crate::Options {
                configuration: crate::Configuration::of(target),
                overrides: crate::profile::Overrides::default().with_quirk("VmlPictureRoom", room),
                ..crate::Options::default()
            };
            let list = crate::layout(
                &package,
                (&super::testing::Fake, &crate::ArtPictures::new()),
                &options,
            )
            .unwrap()
            .value;
            list.pages()[0]
                .items()
                .iter()
                .find_map(|item| match item {
                    Item::Image(image) => Some((
                        [
                            image.x,
                            image.y,
                            image.x + image.width,
                            image.y + image.height,
                        ]
                        .map(Length::units),
                        (image.width.units(), image.height.units()),
                    )),
                    _ => None,
                })
                .unwrap()
        };
        let (edges, (width, height)) = image("NaturalScale");
        assert!(edges.iter().all(|edge| edge % twip == 0), "{target}");
        // 79.995 and 20.205 pt in whole dots, within half a twip of each written edge.
        let whole_dots = |exact: i64, drawn: i64| {
            let dots = f_office_units::div_round(exact, dot) * dot;
            (drawn - dots).abs() <= twip
        };
        assert!(
            whole_dots(79_995 * Length::UNITS_PER_POINT / 1000, width),
            "{target}"
        );
        assert!(
            whole_dots(20_205 * Length::UNITS_PER_POINT / 1000, height),
            "{target}"
        );
        let (_, css) = image("AsWritten");
        assert_eq!(
            css,
            (
                80 * Length::UNITS_PER_POINT,
                202 * Length::UNITS_PER_POINT / 10
            ),
            "{target}"
        );
    }
}

#[test]
fn sizes_a_line_by_a_joined_variation_selector_where_the_target_joins_it() {
    use super::EarlierPass;
    use super::testing::{NORMAL, find_all, on_base_with, pass_on};
    use crate::numbering::Numbering;
    use crate::quirks::InvisibleCharacters;
    use crate::text::ShaperSettings;
    // "A ", a selector alone in a run of 24 pt, " B"; then "C" on the next line.
    let selector = "<w:r><w:rPr><w:sz w:val=\"48\"/></w:rPr><w:t>\u{FE0F}</w:t></w:r>";
    let body = format!(
        "<w:p><w:r><w:t xml:space=\"preserve\">A </w:t></w:r>{selector}<w:r><w:t xml:space=\"preserve\"> B</w:t></w:r></w:p><w:p><w:r><w:t>C</w:t></w:r></w:p>"
    );
    let laid_out = |variant| {
        let (device, quirks) = on_base_with(|p| p.with_variant(variant));
        let settings = ShaperSettings::base_with(|p| p.with_variant(variant));
        let pass = pass_on(
            &body,
            (NORMAL, None),
            None,
            Numbering::default(),
            (device, quirks, EarlierPass::default()),
            &(&super::testing::Fake as &dyn crate::Fonts, settings),
        );
        let at = |ch| find_all(&pass.list, ch);
        (at('B'), at('C'), at('\u{FE0F}').len())
    };
    let (b_left, c_left, drawn_left) = laid_out(InvisibleCharacters::TakeNoRoom);
    let (b_joined, c_joined, drawn_joined) =
        laid_out(InvisibleCharacters::OperatorsDrawnSelectorsJoined);
    // The selector takes no room and draws nothing either way, and its run of 24 pt makes the
    // first line taller only where it joins.
    assert_eq!((drawn_left, drawn_joined), (0, 0));
    assert_eq!(b_left.first().map(|b| b.1), b_joined.first().map(|b| b.1));
    let (Some(c_left), Some(c_joined)) = (c_left.first(), c_joined.first()) else {
        panic!("no C");
    };
    assert!(c_joined.2 > c_left.2, "{c_joined:?} {c_left:?}");
}

#[test]
fn a_blanks_only_line_ending_in_a_manual_break_takes_the_breaks_face() {
    use super::testing::{NORMAL, find, lay_out};
    let measure = |runs: &str| {
        let body = format!(
            r#"<w:p><w:pPr><w:rPr><w:sz w:val="24"/></w:rPr></w:pPr>{runs}<w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:t>X</w:t></w:r></w:p>"#
        );
        let list = lay_out(&body, NORMAL, None);
        find(&list, 'X').2
    };
    // Spaces/tabs before a 9 pt break take the 9 pt break's height, whether the blanks are 24 pt
    // or absent; a 24 pt break after a 9 pt space takes the 24 pt break's height.
    let empty_br9 = measure(r#"<w:r><w:rPr><w:sz w:val="18"/></w:rPr><w:br/></w:r>"#);
    let sp24_br9 = measure(
        r#"<w:r><w:rPr><w:sz w:val="48"/></w:rPr><w:t xml:space="preserve"> </w:t></w:r><w:r><w:rPr><w:sz w:val="18"/></w:rPr><w:br/></w:r>"#,
    );
    let tab24_br9 = measure(
        r#"<w:r><w:rPr><w:sz w:val="48"/></w:rPr><w:tab/></w:r><w:r><w:rPr><w:sz w:val="18"/></w:rPr><w:br/></w:r>"#,
    );
    let empty_br24 = measure(r#"<w:r><w:rPr><w:sz w:val="48"/></w:rPr><w:br/></w:r>"#);
    let sp9_br24 = measure(
        r#"<w:r><w:rPr><w:sz w:val="18"/></w:rPr><w:t xml:space="preserve"> </w:t></w:r><w:r><w:rPr><w:sz w:val="48"/></w:rPr><w:br/></w:r>"#,
    );
    // Non-breaking space (U+00A0) is non-blank text and keeps its own 24 pt height.
    let nbsp24_br9 = measure(
        "<w:r><w:rPr><w:sz w:val=\"48\"/></w:rPr><w:t>\u{00A0}</w:t></w:r><w:r><w:rPr><w:sz w:val=\"18\"/></w:rPr><w:br/></w:r>",
    );
    assert_eq!(sp24_br9, empty_br9);
    assert_eq!(tab24_br9, empty_br9);
    assert_eq!(sp9_br24, empty_br24);
    assert_eq!(nbsp24_br9, empty_br24);
    assert!(empty_br24 > empty_br9);
}

#[test]
fn wrapped_floating_overflowing_body_bottom_pushes_anchor_paragraph_to_next_page() {
    use super::testing::{AnchoredShape, NORMAL, SQUARE_WRAP, find, lay_out};
    let filler: String = (0..40)
        .map(|_| r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="293" w:lineRule="exact"/></w:pPr><w:r><w:t>L</w:t></w:r></w:p>"#)
        .collect();
    let anchor = |y_emu: i64, wrap: &str| {
        let drawing = AnchoredShape {
            across: ("column", 3_810_000),
            down: ("paragraph", y_emu),
            size: (1_524_000, 1_524_000),
            wrap,
            outline: None,
            text: None,
        }
        .drawing();
        format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="293" w:lineRule="exact"/></w:pPr><w:r>{drawing}</w:r><w:r><w:t>A</w:t></w:r></w:p>"#
        )
    };
    let sq = SQUARE_WRAP;

    // Mode 15 wrapped 120 pt box at y=658 overflows body_bottom (720) -> anchor moves to page 2.
    let pushed = lay_out(&(filler.clone() + &anchor(0, sq)), NORMAL, Some(15));
    assert_eq!(find(&pushed, 'A').0, 1);

    // Negative offset (-80 pt) keeps box inside body_bottom -> anchor stays on page 1.
    let neg_ok = lay_out(
        &(filler.clone() + &anchor(-1_016_000, sq)),
        NORMAL,
        Some(15),
    );
    assert_eq!(find(&neg_ok, 'A').0, 0);

    // wrapNone and mode 14 stay on page 1.
    let unwrapped = lay_out(
        &(filler.clone() + &anchor(0, "<wp:wrapNone/>")),
        NORMAL,
        Some(15),
    );
    assert_eq!(find(&unwrapped, 'A').0, 0);
    let old_mode = lay_out(&(filler + &anchor(0, sq)), NORMAL, Some(14));
    assert_eq!(find(&old_mode, 'A').0, 0);
}

#[test]
fn hanging_indent_first_line_beside_left_drawing_keeps_first_start_before_mode_15() {
    use super::testing::{AnchoredShape, NORMAL, SQUARE_WRAP, find, lay_out};
    // 1-inch square wrap at left edge of column (914400 EMU = 72 pt, distR = 0).
    let drawing = AnchoredShape {
        across: ("column", 0),
        down: ("paragraph", 0),
        size: (914_400, 914_400),
        wrap: SQUARE_WRAP,
        outline: None,
        text: None,
    }
    .drawing();
    let body = format!(
        concat!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr>"#,
            r#"<w:r>{drawing}</w:r><w:r><w:t>A</w:t></w:r></w:p>"#,
            // left=720 (36 pt), hanging=240 (12 pt) -> first_start = 480 twips (24 pt = 100 dots at 300 dpi).
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/><w:ind w:left="720" w:hanging="240"/></w:pPr><w:r><w:t>H</w:t><w:tab/><w:t>T</w:t></w:r></w:p>"#,
        ),
        drawing = drawing,
    );
    let m15 = lay_out(&body, NORMAL, Some(15));
    let m14 = lay_out(&body, NORMAL, Some(14));
    let units = |twips: i64| Length::from_twips(twips).unwrap().units();
    // Mode 14 shifts the hanging-indent first line right by first_start (480 twips)
    // and shifts its hanging tab stop to wrap_edge + left (720 twips past wrap_edge).
    assert_eq!(find(&m14, 'H').1 - find(&m15, 'H').1, units(480));
    assert_eq!(find(&m14, 'T').1 - find(&m15, 'H').1, units(720));
}

#[test]
fn smartart_tall_baselines() {
    use super::decisions::SmartArtSpacing;
    use crate::profile::{Profile, Target};
    use crate::quirks::SmartArtLowSpacing;
    let u = Length::from_units;
    let mut quirks = Profile::of(Target::base()).unwrap().quirks();
    quirks.smartart_low_spacing = SmartArtLowSpacing::ScaledAscent;
    assert_eq!(
        SmartArtSpacing::of(&quirks).tall_baseline((u(80), u(20), u(150))),
        None
    );
    quirks.smartart_low_spacing = SmartArtLowSpacing::FullDescent;
    let spacing = SmartArtSpacing::of(&quirks);
    // When ascent >= 3/4 of single (e.g., Arial/Calibri), baseline is 3/4 of line height.
    assert_eq!(spacing.tall_baseline((u(80), u(20), u(150))), Some(u(112)));
    assert_eq!(spacing.tall_baseline((u(80), u(20), u(200))), Some(u(150)));
    // When ascent < 3/4 of single (e.g., Courier New), baseline starts from ascent and adds
    // 3/4 of the extra spacing above single.
    assert_eq!(spacing.tall_baseline((u(70), u(30), u(150))), Some(u(107)));
    assert_eq!(spacing.tall_baseline((u(70), u(30), u(200))), Some(u(145)));
}

#[test]
fn keep_lines_paragraph_before_mode_15_shifts_to_wrap_top_when_line_overlaps_it() {
    use super::testing::{AnchoredShape, NORMAL, SQUARE_WRAP, find, lay_out};
    // Anchor line is 240 twips (12 pt); box starts 18 pt (228600 EMU) below anchor top, i.e.,
    // 6 pt below the second paragraph's natural top (12 pt).
    let drawing = AnchoredShape {
        across: ("column", 0),
        down: ("paragraph", 228_600),
        size: (914_400, 914_400),
        wrap: SQUARE_WRAP,
        outline: None,
        text: None,
    }
    .drawing();
    let make = |keep: &str| {
        format!(
            concat!(
                r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr>"#,
                r#"<w:r>{drawing}</w:r><w:r><w:t>A</w:t></w:r></w:p>"#,
                r#"<w:p><w:pPr>{keep}<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>B</w:t></w:r></w:p>"#,
            ),
            drawing = drawing,
            keep = keep,
        )
    };
    let dots = |twips: i64| twips * 300 / 1440;
    let m14_keep = lay_out(&make("<w:keepLines/>"), NORMAL, Some(14));
    let m14_plain = lay_out(&make(""), NORMAL, Some(14));
    let m15_keep = lay_out(&make("<w:keepLines/>"), NORMAL, Some(15));
    // Mode 14 with keepLines moves B down by 6 pt (120 twips = 25 dots at 300 dpi) to the wrap top.
    assert_eq!(find(&m14_keep, 'B').2 - find(&m14_plain, 'B').2, dots(120));
    // Mode 15 with keepLines does not move B.
    assert_eq!(find(&m15_keep, 'B').2, find(&m14_plain, 'B').2);
}

#[test]
fn at_least_line_spacing_pads_single_line_to_document_grid_pitch() {
    use super::testing::{NORMAL, find, lay_out};
    let make = |grid: &str, spacing: &str, snap: &str| {
        format!(
            concat!(
                r#"<w:p><w:pPr>{snap}<w:spacing w:before="0" w:after="0" {spacing}/></w:pPr><w:r><w:t>A</w:t></w:r></w:p>"#,
                r#"<w:p><w:pPr>{snap}<w:spacing w:before="0" w:after="0" {spacing}/></w:pPr><w:r><w:t>B</w:t></w:r></w:p>"#,
                r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>{grid}</w:sectPr>"#,
            ),
            grid = grid,
            spacing = spacing,
            snap = snap,
        )
    };
    let grid = r#"<w:docGrid w:type="lines" w:linePitch="360"/>"#; // 18 pt pitch
    // atLeast 15 pt < 18 pt pitch: snaps line height to 18 pt pitch (same as single on grid).
    let below_pitch = lay_out(
        &make(grid, r#"w:line="300" w:lineRule="atLeast""#, ""),
        NORMAL,
        Some(15),
    );
    let single_grid = lay_out(
        &make(grid, r#"w:line="240" w:lineRule="auto""#, ""),
        NORMAL,
        Some(15),
    );
    assert_eq!(find(&below_pitch, 'A').2, find(&single_grid, 'A').2);
    assert_eq!(find(&below_pitch, 'B').2, find(&single_grid, 'B').2);
    // atLeast 22 pt > 18 pt pitch: keeps 22 pt step, lifts baseline above no-grid atLeast 22 pt.
    let above_pitch = lay_out(
        &make(grid, r#"w:line="440" w:lineRule="atLeast""#, ""),
        NORMAL,
        Some(15),
    );
    let no_grid = lay_out(
        &make("", r#"w:line="440" w:lineRule="atLeast""#, ""),
        NORMAL,
        Some(15),
    );
    let snap_off = lay_out(
        &make(
            grid,
            r#"w:line="440" w:lineRule="atLeast""#,
            r#"<w:snapToGrid w:val="0"/>"#,
        ),
        NORMAL,
        Some(15),
    );
    assert!(find(&above_pitch, 'A').2 < find(&no_grid, 'A').2);
    assert_eq!(find(&snap_off, 'A').2, find(&no_grid, 'A').2);
    // exact 22 pt ignores the document grid.
    let exact_grid = lay_out(
        &make(grid, r#"w:line="440" w:lineRule="exact""#, ""),
        NORMAL,
        Some(15),
    );
    let exact_plain = lay_out(
        &make("", r#"w:line="440" w:lineRule="exact""#, ""),
        NORMAL,
        Some(15),
    );
    assert_eq!(find(&exact_grid, 'A').2, find(&exact_plain, 'A').2);
}

#[test]
fn a_line_on_a_document_grid_stays_on_its_page_while_its_text_ends_above_the_foot() {
    use super::testing::{NORMAL, find, lay_out};
    let doc = |grid: &str, height: i64| {
        let mut lines = String::new();
        for ch in "ABCDEFGHIJ".chars() {
            lines.push_str(r#"<w:p><w:pPr><w:spacing w:after="0"/></w:pPr><w:r><w:t>"#);
            lines.push(ch);
            lines.push_str("</w:t></w:r></w:p>");
        }
        format!(
            r#"{lines}<w:sectPr><w:pgSz w:w="12240" w:h="{height}"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="0" w:footer="0"/>{grid}</w:sectPr>"#
        )
    };
    // Baselines come in device dots of 1/300 inch; a page height in twips is 300/1440 dots.
    let top = 300;
    // Off the grid, a single line reaches this far below its baseline.
    let plain = lay_out(&doc("", 15840), NORMAL, Some(15));
    let (a, b) = (find(&plain, 'A').2, find(&plain, 'B').2);
    let below = (b - a) - (a - top);
    // On the grid, the lowest page that keeps "J" has its foot that far below the baseline.
    let grid = r#"<w:docGrid w:type="lines" w:linePitch="360"/>"#;
    let keeps = |height: i64| find(&lay_out(&doc(grid, height), NORMAL, Some(15)), 'J').0 == 0;
    let (mut fails, mut holds) = (2880, 15840);
    while holds - fails > 1 {
        let mid = i64::midpoint(fails, holds);
        if keeps(mid) {
            holds = mid;
        } else {
            fails = mid;
        }
    }
    let baseline = find(&lay_out(&doc(grid, 15840), NORMAL, Some(15)), 'J').2;
    let foot = (holds - 1440) * 300 / 1440;
    assert!(
        (foot - baseline - below).abs() <= 1,
        "{foot} {baseline} {below}"
    );
}

#[test]
fn zero_at_least_line_spacing_leaves_paragraph_off_document_grid() {
    use super::testing::{NORMAL, find, lay_out};
    let make = |grid: &str, spacing: &str| {
        format!(
            concat!(
                r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" {spacing}/></w:pPr><w:r><w:t>A</w:t></w:r></w:p>"#,
                r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" {spacing}/></w:pPr><w:r><w:t>B</w:t></w:r></w:p>"#,
                r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>{grid}</w:sectPr>"#,
            ),
            grid = grid,
            spacing = spacing,
        )
    };
    let grid = r#"<w:docGrid w:type="lines" w:linePitch="360"/>"#;
    let zero_grid = lay_out(
        &make(grid, r#"w:line="0" w:lineRule="atLeast""#),
        NORMAL,
        Some(15),
    );
    let zero_plain = lay_out(
        &make("", r#"w:line="0" w:lineRule="atLeast""#),
        NORMAL,
        Some(15),
    );
    let one_twip_grid = lay_out(
        &make(grid, r#"w:line="1" w:lineRule="atLeast""#),
        NORMAL,
        Some(15),
    );
    let single_grid = lay_out(
        &make(grid, r#"w:line="240" w:lineRule="auto""#),
        NORMAL,
        Some(15),
    );
    assert_eq!(find(&zero_grid, 'A').2, find(&zero_plain, 'A').2);
    assert_eq!(find(&zero_grid, 'B').2, find(&zero_plain, 'B').2);
    assert_eq!(find(&one_twip_grid, 'A').2, find(&single_grid, 'A').2);
    assert_eq!(find(&one_twip_grid, 'B').2, find(&single_grid, 'B').2);
}

fn grid_inline_object_next_y(cy_emu: i64, spacing: &str, text_prefix: &str, mode: u32) -> i64 {
    use super::testing::{NORMAL, find, lay_out};
    use crate::ns::{A, WP, WPS};
    let rect = format!(
        r#"<w:drawing><wp:inline xmlns:wp="{WP}" distT="0" distB="0" distL="0" distR="0"><wp:extent cx="127000" cy="{cy_emu}"/><a:graphic xmlns:a="{A}"><a:graphicData><wps:wsp xmlns:wps="{WPS}"><wps:spPr><a:prstGeom prst="rect"/></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing>"#
    );
    let body = format!(
        concat!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" {spacing}/><w:rPr><w:sz w:val="48"/></w:rPr></w:pPr>"#,
            r#"{text_prefix}<w:r><w:rPr><w:sz w:val="48"/></w:rPr>{rect}</w:r></w:p>"#,
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="520" w:lineRule="exact"/></w:pPr><w:r><w:t>B</w:t></w:r></w:p>"#,
            r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/><w:docGrid w:type="lines" w:linePitch="360"/></w:sectPr>"#,
        ),
        spacing = spacing,
        text_prefix = text_prefix,
        rect = rect,
    );
    let list = lay_out(&body, NORMAL, Some(mode));
    find(&list, 'B').2
}

#[test]
fn inline_object_alone_on_document_grid_steps_by_object_height() {
    // 18 pt pitch with a 24 pt mark (single > 18 pt):
    // 10 pt object alone takes 1 step (18 pt), whereas 19 pt object or text+object takes 2 steps (36 pt).
    let single = r#"w:line="240" w:lineRule="auto""#;
    let short_14 = grid_inline_object_next_y(127_000, single, "", 14);
    let short_15 = grid_inline_object_next_y(127_000, single, "", 15);
    let tall_14 = grid_inline_object_next_y(241_300, single, "", 14);
    let with_text = grid_inline_object_next_y(
        127_000,
        single,
        r#"<w:r><w:rPr><w:sz w:val="48"/></w:rPr><w:t>A</w:t></w:r>"#,
        14,
    );
    assert_eq!(short_14, short_15);
    // 18 pt difference on the 300 dpi (0.24 pt/dot) test device is 75 dots.
    assert!(
        (tall_14 - short_14 - 75).abs() <= 1,
        "{tall_14} vs {short_14}"
    );
    assert_eq!(with_text, tall_14);
}

#[test]
fn inline_object_alone_on_document_grid_handles_multiple_and_at_least() {
    let single = r#"w:line="240" w:lineRule="auto""#;
    let base = grid_inline_object_next_y(127_000, single, "", 14);
    // 1.5x spacing on 18 pt pitch = 27 pt (+9 pt = ~37-38 dots above 18 pt).
    let mult_15 = grid_inline_object_next_y(127_000, r#"w:line="360" w:lineRule="auto""#, "", 14);
    assert!((mult_15 - base - 38).abs() <= 1, "{mult_15} vs {base}");
    // atLeast 12 pt <= 18 pt stays at 1 step; atLeast 30 pt > 18 pt takes 30 pt (+12 pt = 50 dots).
    let al_12 = grid_inline_object_next_y(127_000, r#"w:line="240" w:lineRule="atLeast""#, "", 14);
    let al_30 = grid_inline_object_next_y(127_000, r#"w:line="600" w:lineRule="atLeast""#, "", 14);
    assert_eq!(al_12, base);
    assert!((al_30 - base - 50).abs() <= 1, "{al_30} vs {base}");
}

#[test]
fn short_inline_object_alone_under_at_least_takes_minimum_or_object_height() {
    use super::testing::{NORMAL, find, lay_out};
    use crate::ns::{A, WP, WPS};
    let drawing = |cy_emu: i64| {
        format!(
            r#"<w:r><w:drawing><wp:inline xmlns:wp="{WP}" distT="0" distB="0" distL="0" distR="0"><wp:extent cx="127000" cy="{cy_emu}"/><a:graphic xmlns:a="{A}"><a:graphicData><wps:wsp xmlns:wps="{WPS}"><wps:spPr><a:prstGeom prst="rect"/></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
        )
    };
    let gap = |spacing: &str, middle: &str, mode: Option<u32>| {
        let body = format!(
            concat!(
                r#"<w:p><w:r><w:t>A</w:t></w:r></w:p>"#,
                r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" {spacing}/></w:pPr>{middle}</w:p>"#,
                r#"<w:p><w:r><w:t>B</w:t></w:r></w:p>"#,
            ),
            spacing = spacing,
            middle = middle,
        );
        let list = lay_out(&body, NORMAL, mode);
        find(&list, 'B').2 - find(&list, 'A').2
    };
    let short = drawing(63_500); // 5 pt, shorter than 12 pt Fake font single line
    let zero_min = r#"w:line="0" w:lineRule="atLeast""#;
    let mid_min = r#"w:line="160" w:lineRule="atLeast""#;
    let tall_min = r#"w:line="400" w:lineRule="atLeast""#;
    for mode in [Some(15), None] {
        // Under auto, the short inline object takes the font single line; under atLeast,
        // it takes max(min, object_height) while an empty or text paragraph keeps single.
        let auto_gap = gap(r#"w:line="240" w:lineRule="auto""#, &short, mode);
        let zero_obj = gap(zero_min, &short, mode);
        let mid_obj = gap(mid_min, &short, mode);
        let tall_obj = gap(tall_min, &short, mode);
        let zero_empty = gap(zero_min, "", mode);
        let zero_text = gap(zero_min, "<w:r><w:t>x</w:t></w:r>", mode);
        assert_eq!(zero_empty, auto_gap);
        assert_eq!(zero_text, auto_gap);
        assert!(zero_obj < auto_gap, "{zero_obj} vs {auto_gap}");
        assert!(mid_obj > zero_obj && mid_obj < auto_gap);
        assert!(tall_obj > auto_gap);
    }
}

#[test]
fn trailing_spaces_after_overflowing_inline_object_stay_on_line_from_mode_15() {
    use super::testing::{NORMAL, find, on_base_with, pass_with};
    use crate::ns::{A, WP, WPS};
    use crate::numbering::Numbering;
    use crate::quirks::ObjectLineMultiple;
    let row_gap = |tail: &str, mode: Option<u32>| {
        // 301 pt wide x 7 pt tall inline drawing inside a 300 pt (6000 dxa) cell.
        let rect = format!(
            r#"<w:drawing><wp:inline xmlns:wp="{WP}" distT="0" distB="0" distL="0" distR="0"><wp:extent cx="3822700" cy="88900"/><a:graphic xmlns:a="{A}"><a:graphicData><wps:wsp xmlns:wps="{WPS}"><wps:spPr><a:prstGeom prst="rect"/></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing>"#
        );
        let tail_run = if tail.is_empty() {
            String::new()
        } else {
            format!(r#"<w:r><w:t xml:space="preserve">{tail}</w:t></w:r>"#)
        };
        let body = format!(
            concat!(
                r#"<w:tbl><w:tblPr><w:tblW w:w="8000" w:type="dxa"/><w:tblLayout w:type="fixed"/>"#,
                r#"<w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr>"#,
                r#"<w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="6000"/></w:tblGrid>"#,
                r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc>"#,
                r#"<w:tc><w:tcPr><w:tcW w:w="6000" w:type="dxa"/></w:tcPr><w:p><w:r>{rect}</w:r>{tail_run}</w:p></w:tc></w:tr></w:tbl>"#,
                r#"<w:p><w:r><w:t>B</w:t></w:r></w:p>"#,
            ),
            rect = rect,
            tail_run = tail_run,
        );
        let target = on_base_with(|profile| profile.with_variant(ObjectLineMultiple::ObjectRun));
        let list = pass_with(&body, (NORMAL, mode), None, Numbering::default(), target).list;
        find(&list, 'B').2 - find(&list, 'A').2
    };
    // Mode 15: trailing spaces stay on line 1 (same height as object alone), while text wraps.
    let alone_15 = row_gap("", Some(15));
    assert_eq!(row_gap(" ", Some(15)), alone_15);
    assert_eq!(row_gap("   ", Some(15)), alone_15);
    let text_15 = row_gap("x", Some(15));
    assert!(text_15 > alone_15);
    // Before mode 15: trailing spaces wrap onto line 2, and the soft-wrapped object-only first
    // line takes the object's own height (7 pt) rather than the font's single line (12 pt).
    let space_old = row_gap(" ", None);
    let text_old = row_gap("x", None);
    assert_eq!(space_old, text_old);
    assert!(space_old > alone_15 && space_old < text_15);
}

#[test]
fn wmf_picture_clips_to_its_shown_box() {
    let mut recs = Vec::new();
    let push_rec = |buf: &mut Vec<u8>, fn_code: u16, params: &[i16]| {
        let words = u32::try_from(3 + params.len()).unwrap();
        buf.extend_from_slice(&words.to_le_bytes());
        buf.extend_from_slice(&fn_code.to_le_bytes());
        for p in params {
            buf.extend_from_slice(&p.to_le_bytes());
        }
    };
    push_rec(&mut recs, 0x020B, &[0, 0]);
    push_rec(&mut recs, 0x020C, &[100, 100]);
    push_rec(&mut recs, 0x041B, &[120, 120, -20, -20]);
    push_rec(&mut recs, 0x0000, &[]);
    let mut wmf = Vec::new();
    let file_words = u32::try_from(9 + recs.len() / 2).unwrap();
    wmf.extend_from_slice(&1u16.to_le_bytes());
    wmf.extend_from_slice(&9u16.to_le_bytes());
    wmf.extend_from_slice(&0x0300u16.to_le_bytes());
    wmf.extend_from_slice(&file_words.to_le_bytes());
    wmf.extend_from_slice(&0u16.to_le_bytes());
    wmf.extend_from_slice(&7u32.to_le_bytes());
    wmf.extend_from_slice(&0u16.to_le_bytes());
    wmf.extend_from_slice(&recs);

    let cx = 100 * 12_700;
    let body = format!(
        concat!(
            r#"<w:p><w:r><w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
            r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
            r#"xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">"#,
            r#"<wp:inline><wp:extent cx="{cx}" cy="{cx}"/><a:graphic><a:graphicData>"#,
            r#"<pic:pic><pic:blipFill><a:blip r:embed="p1"/></pic:blipFill></pic:pic>"#,
            r#"</a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
            r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#,
        ),
        cx = cx,
    );
    let bytes = crate::testing::docx(&body)
        .relationship(crate::testing::DOCUMENT, "p1", "image", "media/p.wmf")
        .part("word/media/p.wmf", wmf)
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let list = crate::layout(
        &package,
        (&super::testing::Fake, &crate::ArtPictures::new()),
        &crate::Options::default(),
    )
    .unwrap()
    .value;
    let group = list.pages()[0]
        .items()
        .iter()
        .find_map(|item| match item {
            f_office_paint::Item::Group(group) => Some(group),
            _ => None,
        })
        .expect("WMF picture emits a display-list group");
    let clip = group
        .clip
        .as_ref()
        .expect("WMF picture group clips to the picture's shown box");
    let expected = f_office_paint::GroupClip::rect(
        Length::from_points(72).unwrap(),
        Length::from_points(72).unwrap(),
        Length::from_points(100).unwrap(),
        Length::from_points(100).unwrap(),
    );
    assert_eq!(clip, &expected);
}

#[test]
fn places_tall_inline_picture_under_short_multiple_spacing() {
    fn find_image_bottom(items: &[f_office_paint::Item]) -> Option<Length> {
        items.iter().find_map(|item| match item {
            f_office_paint::Item::Image(im) => Some(im.y + im.height),
            f_office_paint::Item::Group(g) => find_image_bottom(&g.items),
            _ => None,
        })
    }
    // Fake font at 12 pt has ascent = 9.6 pt (80% of 12 pt), descent = 2.4 pt (20% of 12 pt),
    // single = 12.0 pt. For a 48 pt picture at m = 0.5 (w:line="120"):
    // - with text: baseline shifts up by 0.5 * ascent = 4.8 pt, next line moves up by 0.5 * single = 6.0 pt;
    // - alone: picture bottom and next line both move up by 0.5 * single = 6.0 pt;
    // - with text and lowered 6 pt (depth = 6 pt > descent = 2.4 pt):
    //   next line moves up by 0.5 * single = 6.0 pt, baseline shifts up by 3.0 pt (0.5 * depth below line bottom).
    let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x14\x00\x00\x00\x0f\x08\x02\x00\x00\x00\x00\x00\x00\x00".to_vec();
    let cx = 20 * 12_700;
    let cy = 48 * 12_700;
    let pic_xml = format!(
        concat!(
            r#"<w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
            r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
            r#"xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">"#,
            r#"<wp:inline><wp:extent cx="{cx}" cy="{cy}"/><a:graphic><a:graphicData>"#,
            r#"<pic:pic><pic:blipFill><a:blip r:embed="p1"/></pic:blipFill></pic:pic>"#,
            r#"</a:graphicData></a:graphic></wp:inline></w:drawing>"#,
        ),
        cx = cx,
        cy = cy,
    );
    let measure = |with_text: bool, pos: Option<i32>, line_240: i32| -> (Length, Length, Length) {
        let lead = if with_text {
            r#"<w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t>H</w:t></w:r>"#
        } else {
            ""
        };
        let pos_xml = pos.map_or_else(String::new, |p| format!(r#"<w:position w:val="{p}"/>"#));
        let body = format!(
            concat!(
                r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{line}" w:lineRule="auto"/>"#,
                r#"<w:rPr><w:sz w:val="24"/></w:rPr></w:pPr>{lead}"#,
                r#"<w:r><w:rPr><w:sz w:val="24"/>{pos}</w:rPr>{pic}</w:r></w:p>"#,
                r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/>"#,
                r#"<w:rPr><w:sz w:val="24"/></w:rPr></w:pPr>"#,
                r#"<w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t>N</w:t></w:r></w:p>"#,
                r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#,
            ),
            line = line_240,
            lead = lead,
            pos = pos_xml,
            pic = pic_xml,
        );
        let bytes = crate::testing::docx(&body)
            .relationship(crate::testing::DOCUMENT, "p1", "image", "media/p.png")
            .part("word/media/p.png", png.clone())
            .zip()
            .unwrap();
        let package =
            f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
        let list = crate::layout(
            &package,
            (&super::testing::Fake, &crate::ArtPictures::new()),
            &crate::Options::default(),
        )
        .unwrap()
        .value;
        let items = list.pages()[0].items();
        let img_bot = find_image_bottom(items).expect("inline picture emits an image");
        let glyph_ys: Vec<Length> = items
            .iter()
            .filter_map(|item| match item {
                f_office_paint::Item::Glyphs(g) => g.glyphs.first().map(|gl| gl.y),
                _ => None,
            })
            .collect();
        let next_y = *glyph_ys.last().expect("next paragraph emits glyphs");
        let first_y = if with_text { glyph_ys[0] } else { img_bot };
        (first_y, img_bot, next_y)
    };
    let near = |actual: Length, expected_tenths: i64| {
        let target = Length::from_units(expected_tenths * Length::UNITS_PER_POINT / 10);
        let tol = Length::from_units(Length::UNITS_PER_POINT / 4);
        assert!(
            (actual - target).units().abs() <= tol.units(),
            "got {} units, expected ~{} units",
            actual.units(),
            target.units()
        );
    };

    let (base_txt_y, base_txt_bot, base_txt_next) = measure(true, None, 240);
    let (half_txt_y, half_txt_bot, half_txt_next) = measure(true, None, 120);
    near(base_txt_y - half_txt_y, 48);
    near(base_txt_bot - half_txt_bot, 48);
    near(base_txt_next - half_txt_next, 60);

    let (_, base_alone_bot, base_alone_next) = measure(false, None, 240);
    let (_, half_alone_bot, half_alone_next) = measure(false, None, 120);
    near(base_alone_bot - half_alone_bot, 60);
    near(base_alone_next - half_alone_next, 60);

    let (base_low_y, _, base_low_next) = measure(true, Some(-12), 240);
    let (half_low_y, half_low_bot, half_low_next) = measure(true, Some(-12), 120);
    near(base_low_next - half_low_next, 60);
    near(base_low_y - half_low_y, 30);
    near(half_low_bot - half_low_y, 60);
}

fn collect_glyph_starts(items: &[f_office_paint::Item], out: &mut Vec<(Length, Length)>) {
    for item in items {
        match item {
            f_office_paint::Item::Glyphs(run) => {
                if let Some(g) = run.glyphs.first() {
                    out.push((g.x, g.y));
                }
            }
            f_office_paint::Item::Group(group) => collect_glyph_starts(&group.items, out),
            _ => {}
        }
    }
}

fn floating_table_case(
    ctxt: bool,
    cell_style: &str,
    tblp_y: i32,
    width: u32,
) -> Vec<(Length, Length)> {
    let styles = r#"
        <w:docDefaults>
            <w:pPrDefault><w:pPr>
                <w:spacing w:after="160" w:line="240" w:lineRule="auto"/>
            </w:pPr></w:pPrDefault>
        </w:docDefaults>
        <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
            <w:name w:val="Normal"/>
        </w:style>
        <w:style w:type="paragraph" w:styleId="Heading1">
            <w:name w:val="heading 1"/>
            <w:basedOn w:val="Normal"/>
        </w:style>
    "#;
    let cx = if ctxt { "<w:contextualSpacing/>" } else { "" };
    let cs = if cell_style == "Normal" {
        String::new()
    } else {
        format!(r#"<w:pStyle w:val="{cell_style}"/>"#)
    };
    let body = format!(
        r#"
        <w:p><w:pPr>{cx}</w:pPr><w:r><w:t>A</w:t></w:r></w:p>
        <w:tbl>
            <w:tblPr>
                <w:tblpPr w:leftFromText="141" w:rightFromText="141"
                          w:vertAnchor="text" w:horzAnchor="margin"
                          w:tblpX="0" w:tblpY="{tblp_y}"/>
                <w:tblW w:w="{width}" w:type="dxa"/>
            </w:tblPr>
            <w:tblGrid><w:gridCol w:w="{width}"/></w:tblGrid>
            <w:tr><w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr>
                <w:p><w:pPr>{cs}{cx}</w:pPr><w:r><w:t>T</w:t></w:r></w:p>
            </w:tc></w:tr>
        </w:tbl>
        <w:p><w:pPr>{cx}</w:pPr><w:r><w:t>B</w:t></w:r></w:p>
        <w:sectPr>
            <w:pgSz w:w="11906" w:h="16838"/>
            <w:pgMar w:top="1440" w:right="1153" w:bottom="1440" w:left="1153"/>
        </w:sectPr>"#
    );
    let bytes = crate::testing::WordParts::word_part(
        crate::testing::docx(&body),
        "styles",
        "styles",
        "styles.xml",
        "styles",
        styles,
    )
    .zip()
    .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let list = crate::layout(
        &package,
        (&super::testing::Fake, &crate::ArtPictures::new()),
        &crate::Options::default(),
    )
    .unwrap()
    .value;
    let mut out = Vec::new();
    collect_glyph_starts(list.pages()[0].items(), &mut out);
    out
}

#[test]
fn floating_table_contextual_spacing_and_body_upward_wrap() {
    // Contextual spacing drops the 8 pt after-space before a floating table whose first cell
    // shares the preceding style, and keeps it when the first cell has a different style.
    let kept = floating_table_case(false, "Normal", 0, 9600);
    let dropped = floating_table_case(true, "Normal", 0, 9600);
    let diff_cell = floating_table_case(true, "Heading1", 0, 9600);
    assert_eq!((kept.len(), dropped.len(), diff_cell.len()), (3, 3, 3));
    let pt = |n: i64| Length::from_units(n * Length::UNITS_PER_POINT);
    assert!(
        (kept[1].1 - dropped[1].1 - pt(8)).units().abs() < Length::UNITS_PER_POINT / 2,
        "matching first cell should drop 8 pt after-space: kept={kept:?}, dropped={dropped:?}"
    );
    assert_eq!(diff_cell[1].1, kept[1].1);

    // A full-width body text-anchored floating table with negative tblpY overlapping paragraph A
    // stays pinned above and pushes paragraph A below the table.
    let upward = floating_table_case(true, "Normal", -52, 9600);
    assert_eq!(upward.len(), 3);
    assert!(upward[1].1 < upward[0].1 && upward[0].1 < upward[2].1);

    // A narrow negative-tblpY body table wraps A beside it to the right.
    let narrow = floating_table_case(true, "Normal", -52, 4000);
    assert_eq!(narrow.len(), 3);
    assert!(narrow[0].0 > narrow[1].0 + pt(150));
}

fn justified_first_line_gaps(ea_attr: &str, use_fe: bool, runs_xml: &str) -> Vec<i64> {
    let styles = format!(
        r#"
        <w:docDefaults>
            <w:rPrDefault><w:rPr>
                <w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" {ea_attr}/>
                <w:sz w:val="22"/><w:szCs w:val="22"/>
            </w:rPr></w:rPrDefault>
        </w:docDefaults>
        <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
            <w:name w:val="Normal"/>
        </w:style>"#
    );
    let body = format!(
        r#"
        <w:p>
            <w:pPr><w:jc w:val="both"/></w:pPr>
            {runs_xml}
        </w:p>
        <w:sectPr>
            <w:pgSz w:w="4200" w:h="15840"/>
            <w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/>
        </w:sectPr>"#
    );
    let fe = if use_fe { "<w:useFELayout/>" } else { "" };
    let settings = format!(
        r#"<w:compat>{fe}<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>"#
    );
    let bytes = crate::testing::WordParts::word_part(
        crate::testing::WordParts::word_part(
            crate::testing::docx(&body),
            "styles",
            "styles",
            "styles.xml",
            "styles",
            &styles,
        ),
        "settings",
        "settings",
        "settings.xml",
        "settings",
        &settings,
    )
    .zip()
    .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let list = crate::layout(
        &package,
        (&super::testing::Fake, &crate::ArtPictures::new()),
        &crate::Options::default(),
    )
    .unwrap()
    .value;
    let mut first_y = None;
    let mut xs = Vec::new();
    for item in list.pages()[0].items() {
        if let f_office_paint::Item::Glyphs(run) = item {
            for gl in &run.glyphs {
                let y = *first_y.get_or_insert(gl.y);
                if (gl.y - y).units().abs() < Length::UNITS_PER_POINT {
                    xs.push(gl.x.units());
                }
            }
        }
    }
    xs.windows(2).map(|w| w[1] - w[0]).collect()
}

#[test]
fn east_asian_default_defers_spaces_beside_inline_equation_to_phase_3() {
    let runs = concat!(
        r#"<w:r><w:t xml:space="preserve">aa bb </w:t></w:r>"#,
        r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x</m:t></m:r></m:oMath>"#,
        r#"<w:r><w:t xml:space="preserve"> cc dd eeeeeeeeeeeeeeeeee</w:t></w:r>"#,
    );
    // Line 1 carries "aa bb x cc dd"; pick the 4 inter-word gaps (> 200_000 half-EMUs) and
    // compare the 2 gaps surrounding 'x' against the 2 outer word gaps.
    let latin = justified_first_line_gaps(r#"w:eastAsia="Times New Roman""#, false, runs);
    let ea_attr = format!(r#"w:eastAsia="{}""#, super::testing::EAST_ASIAN_FAKE);
    let east_asian = justified_first_line_gaps(&ea_attr, false, runs);
    assert_eq!(latin.len(), east_asian.len());
    let word_gaps =
        |gaps: &[i64]| -> Vec<i64> { gaps.iter().copied().filter(|&g| g > 200_000).collect() };
    let lg = word_gaps(&latin);
    let eg = word_gaps(&east_asian);
    assert_eq!((lg.len(), eg.len()), (4, 4), "latin={lg:?}, ea={eg:?}");
    // Latin default: all 4 spaces stretch equally (outer == inner beside equation).
    assert!(
        (lg[0] - lg[1]).abs() < Length::UNITS_PER_POINT / 2
            && (lg[3] - lg[2]).abs() < Length::UNITS_PER_POINT / 2,
        "latin default should stretch all spaces equally: {lg:?}"
    );
    // East Asian default: spaces beside the inline equation skip Phase 1 and trail outer spaces.
    assert!(
        eg[0] > eg[1] + Length::UNITS_PER_POINT / 2 && eg[3] > eg[2] + Length::UNITS_PER_POINT / 2,
        "East Asian default should leave math-adjacent spaces narrower than outer spaces: {eg:?}"
    );
}

#[test]
fn east_asian_gap_spread_follows_east_asian_default_font_not_use_fe_layout() {
    let ea_attr = format!(r#"w:eastAsia="{}""#, super::testing::EAST_ASIAN_FAKE);
    // Pure CJK line without interior spaces (the space before the wrapped token is stripped at the
    // line end): spreads under East Asian docDefaults even with useFELayout off, and stays natural
    // under Latin docDefaults even with useFELayout on.
    let cjk_runs = r"<w:r><w:t>永永永永永永永永永永永永永永永 eeeeeeeeeeeeeeeeee</w:t></w:r>";
    let ea_nofe = justified_first_line_gaps(&ea_attr, false, cjk_runs);
    let latin_fe = justified_first_line_gaps(r#"w:eastAsia="Times New Roman""#, true, cjk_runs);
    let latin_nofe = justified_first_line_gaps(r#"w:eastAsia="Times New Roman""#, false, cjk_runs);
    assert_eq!(latin_fe, latin_nofe);
    assert!(
        ea_nofe.iter().sum::<i64>() > latin_fe.iter().sum::<i64>() + 5 * Length::UNITS_PER_POINT,
        "EA default without useFELayout should spread CJK gaps: ea_nofe={ea_nofe:?}, latin_fe={latin_fe:?}"
    );

    // Touching inline equation ("aa bb[x]. cc dd"): opens outer Phase-3 gaps around 'x' under
    // East Asian docDefaults without useFELayout, and keeps 'x' tight under Latin docDefaults.
    let touching_eq = concat!(
        r#"<w:r><w:t xml:space="preserve">aa bb</w:t></w:r>"#,
        r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x</m:t></m:r></m:oMath>"#,
        r#"<w:r><w:t xml:space="preserve">. cc dd eeeeeeeeeeeeeeeeee</w:t></w:r>"#,
    );
    let eq_ea = justified_first_line_gaps(&ea_attr, false, touching_eq);
    let eq_latin = justified_first_line_gaps(r#"w:eastAsia="Times New Roman""#, true, touching_eq);
    assert_eq!(eq_ea.len(), eq_latin.len());
    // Index 4 is 'b' -> 'x' and index 5 is 'x' -> '.' (spaces are emitted as glyphs too).
    assert!(
        eq_ea[4] > eq_latin[4] + Length::UNITS_PER_POINT
            && eq_ea[5] > eq_latin[5] + Length::UNITS_PER_POINT,
        "touching m:oMath should open outer Phase-3 gaps under EA default: ea={eq_ea:?}, latin={eq_latin:?}"
    );
}

#[test]
fn html_div_margins_indent_and_collapse_at_div_boundaries() {
    use crate::testing::WordParts;
    let web = concat!(
        r#"<w:divs>"#,
        r#"<w:div w:id="1"><w:marLeft w:val="240"/><w:marTop w:val="240"/><w:marBottom w:val="360"/>"#,
        r#"<w:divsChild><w:div w:id="2"><w:marLeft w:val="360"/><w:marTop w:val="160"/>"#,
        r#"<w:marBottom w:val="160"/></w:div></w:divsChild></w:div>"#,
        r#"</w:divs>"#,
    );
    let body = concat!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="160" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:divId w:val="1"/><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:divId w:val="1"/><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:divId w:val="2"/><w:ind w:left="120"/><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p>"#,
    );
    let bytes = crate::testing::docx(body)
        .plain_styles()
        .word_part("w1", "webSettings", "webSettings.xml", "webSettings", web)
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let list = crate::layout(
        &package,
        (&super::testing::Fake, &crate::ArtPictures::new()),
        &crate::Options::default(),
    )
    .unwrap()
    .value;
    let pts: Vec<(i64, i64)> = list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            f_office_paint::Item::Glyphs(run) => {
                run.glyphs.first().map(|g| (g.x.units(), g.y.units()))
            }
            _ => None,
        })
        .collect();
    let [(ax, ay), (bx, by), (cx, cy), (dx, dy), (ex, ey)] = pts.as_slice() else {
        panic!("expected 5 lines, got {pts:?}");
    };
    let pt = |n| Length::from_points(n).unwrap().units();
    let checks = [
        // Horizontal indents: div 1 adds 12 pt; div 2 inside div 1 + ind left 6 pt adds 36 pt.
        (bx - ax, pt(12)),
        (cx - ax, pt(12)),
        (dx - ax, pt(36)),
        (ex - ax, pt(0)),
        // Vertical steps (12 pt exact line height):
        // A->B: max(after 8pt, div1 top 12pt) = 12pt -> 24pt; B->C: same div -> 12pt;
        // C->D: enter div2 top 8pt -> 20pt; D->E: exit div2(8pt)+div1(18pt) -> max 18pt -> 30pt.
        (by - ay, pt(24)),
        (cy - by, pt(12)),
        (dy - cy, pt(20)),
        (ey - dy, pt(30)),
    ];
    assert!(
        checks
            .iter()
            .all(|&(actual, expected)| (actual - expected).abs() < Length::UNITS_PER_TWIP),
        "unexpected div layout steps: {checks:?}"
    );
}

#[test]
fn center_group_display_math_aligns_broken_lines_to_widest_line_left_edge() {
    use crate::testing::WordParts;
    let body = concat!(
        r#"<w:p><m:oMathPara xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:oMath>"#,
        r#"<m:r><m:t>a</m:t></m:r><m:r><w:br/></m:r><m:r><m:t>aaaa</m:t></m:r>"#,
        r#"</m:oMath></m:oMathPara></w:p>"#,
    );
    let bytes = crate::testing::docx(body).plain_styles().zip().unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let list = crate::layout(
        &package,
        (&super::testing::Fake, &crate::ArtPictures::new()),
        &crate::Options::default(),
    )
    .unwrap()
    .value;
    let xs: Vec<i64> = list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            f_office_paint::Item::Glyphs(run) => run.glyphs.first().map(|g| g.x.units()),
            _ => None,
        })
        .collect();
    let [x1, x2] = xs.as_slice() else {
        panic!("expected 2 display lines, got {xs:?}");
    };
    // Both lines start at the centered left edge of the wider second line (not independently centered).
    assert!(
        (x1 - x2).abs() <= Length::UNITS_PER_POINT / 4,
        "centerGroup lines diverged: x1={x1}, x2={x2}"
    );
}

fn first_glyph_xs(body: &str) -> Vec<i64> {
    use crate::testing::WordParts;
    let bytes = crate::testing::docx(body).plain_styles().zip().unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let list = crate::layout(
        &package,
        (&super::testing::Fake, &crate::ArtPictures::new()),
        &crate::Options::default(),
    )
    .unwrap()
    .value;
    list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            f_office_paint::Item::Glyphs(run) => run.glyphs.first().map(|g| g.x.units()),
            _ => None,
        })
        .collect()
}

#[test]
fn mixed_paragraph_br_isolated_equations_take_display_alignment_and_center_group() {
    let m = r#"xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math""#;
    // Text + w:br + two oMathPara (centerGroup) + internal trailing w:br + text:
    let body = format!(
        concat!(
            "<w:p><w:r><w:t>Intro</w:t></w:r><w:r><w:br/></w:r>",
            "<m:oMathPara {m}><m:oMath><m:r><m:t>aaaa</m:t></m:r><m:r><w:br/></m:r></m:oMath>",
            "<m:oMath><m:r><m:t>a</m:t></m:r><m:r><w:br/></m:r></m:oMath></m:oMathPara>",
            "<w:r><w:t>After</w:t></w:r></w:p>",
        ),
        m = m
    );
    let xs = first_glyph_xs(&body);
    let [x_intro, x_eq1, x_eq2, x_after] = xs.as_slice() else {
        panic!("expected 4 lines, got {xs:?}");
    };
    let tol = Length::UNITS_PER_POINT / 4;
    assert!(
        (x_intro - x_after).abs() <= tol
            && *x_eq1 > x_intro + Length::UNITS_PER_POINT * 20
            && (x_eq1 - x_eq2).abs() <= tol,
        "unexpected mixed-paragraph xs: {xs:?}"
    );
}

#[test]
fn mixed_paragraph_bare_omath_after_br_centers_while_cr_stays_left() {
    let m = r#"xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math""#;
    let body = format!(
        concat!(
            "<w:p><w:r><w:t>A</w:t></w:r><w:r><w:br/></w:r>",
            "<m:oMath {m}><m:r><m:t>x</m:t></m:r></m:oMath></w:p>",
            "<w:p><w:r><w:t>B</w:t></w:r><w:r><w:cr/></w:r>",
            "<m:oMathPara {m}><m:oMath><m:r><m:t>y</m:t></m:r></m:oMath></m:oMathPara></w:p>",
        ),
        m = m
    );
    let xs = first_glyph_xs(&body);
    let [x_a, x_bare, x_b, x_after_cr] = xs.as_slice() else {
        panic!("expected 4 lines, got {xs:?}");
    };
    let tol = Length::UNITS_PER_POINT / 4;
    assert!(
        *x_bare > x_a + Length::UNITS_PER_POINT * 20 && (x_after_cr - x_b).abs() <= tol,
        "bare oMath after w:br should center while oMathPara after w:cr stays left: {xs:?}"
    );
}

fn first_glyph_xs_with_settings(body: &str, settings_inner: &str) -> Vec<i64> {
    use crate::testing::WordParts;
    let bytes = crate::testing::docx(body)
        .plain_styles()
        .word_part(
            "rSettings",
            "settings",
            "settings.xml",
            "settings",
            settings_inner,
        )
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let list = crate::layout(
        &package,
        (&super::testing::Fake, &crate::ArtPictures::new()),
        &crate::Options::default(),
    )
    .unwrap()
    .value;
    list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            f_office_paint::Item::Glyphs(run) => run.glyphs.first().map(|g| g.x.units()),
            _ => None,
        })
        .collect()
}

#[test]
fn disp_def_off_applies_nested_alignment_and_ignores_math_margins() {
    let m = r#"xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math""#;
    let eq = |jc: Option<&str>| {
        let pr = jc.map_or_else(String::new, |v| {
            format!(r#"<m:oMathParaPr><m:jc m:val="{v}"/></m:oMathParaPr>"#)
        });
        format!("<m:oMathPara {m}>{pr}<m:oMath><m:r><m:t>x+y=z</m:t></m:r></m:oMath></m:oMathPara>")
    };
    let body = format!(
        concat!(
            "<w:p><w:r><w:t>L</w:t></w:r></w:p>",
            "<w:p>{def_left}</w:p>",
            r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr>{def_left}</w:p>"#,
            r#"<w:p><w:pPr><w:jc w:val="right"/></w:pPr>{def_left}</w:p>"#,
            r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr>{m_center}</w:p>"#,
            r#"<w:p><w:pPr><w:jc w:val="right"/></w:pPr>{m_left}</w:p>"#,
            r#"<w:p><w:pPr><w:jc w:val="left"/></w:pPr>{m_right}</w:p>"#,
        ),
        def_left = eq(None),
        m_center = eq(Some("center")),
        m_left = eq(Some("left")),
        m_right = eq(Some("right")),
    );
    let settings = format!(
        r#"<m:mathPr {m}><m:dispDef m:val="0"/><m:lMargin m:val="720"/><m:rMargin m:val="360"/><m:defJc m:val="centerGroup"/></m:mathPr>"#
    );
    let xs = first_glyph_xs_with_settings(&body, &settings);
    let [
        x_ref,
        x_left,
        x_center,
        x_right,
        x_three_quarter,
        x_ml_wr,
        x_mr_wl,
    ] = xs.as_slice()
    else {
        panic!("expected 7 lines, got {xs:?}");
    };
    let tol = Length::UNITS_PER_POINT / 2;
    assert!(
        (x_left - x_ref).abs() <= tol,
        "dispDef=0 default should sit at left margin (ignoring lMargin): {xs:?}"
    );
    assert!(
        ((x_center - x_left) * 2 - (x_right - x_left)).abs() <= tol,
        "dispDef=0 w:jc=center should center: {xs:?}"
    );
    assert!(
        ((x_three_quarter - x_left) * 4 - (x_right - x_left) * 3).abs() <= tol,
        "dispDef=0 m:jc=center + w:jc=center should sit at 3/4 free space: {xs:?}"
    );
    assert!(
        (x_ml_wr - x_right).abs() <= tol && (x_mr_wl - x_right).abs() <= tol,
        "dispDef=0 m:jc=left+w:jc=right and m:jc=right+w:jc=left should both sit at right: {xs:?}"
    );
}

#[test]
fn disp_def_on_applies_def_jc_and_physical_math_margins_even_in_bidi() {
    let m = r#"xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math""#;
    let body = format!(
        concat!(
            "<w:p><w:r><w:t>L</w:t></w:r></w:p>",
            "<w:p><m:oMathPara {m}><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></m:oMathPara></w:p>",
            "<w:p><w:pPr><w:bidi/></w:pPr><m:oMathPara {m}><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></m:oMathPara></w:p>",
        ),
        m = m
    );
    let settings = format!(
        r#"<m:mathPr {m}><m:dispDef m:val="1"/><m:lMargin m:val="720"/><m:rMargin m:val="0"/><m:defJc m:val="left"/></m:mathPr>"#
    );
    let xs = first_glyph_xs_with_settings(&body, &settings);
    let [x_ref, x_ltr, x_bidi] = xs.as_slice() else {
        panic!("expected 3 lines, got {xs:?}");
    };
    let shift = Length::from_twips(720).unwrap().units();
    let tol = Length::UNITS_PER_POINT / 2;
    assert!(
        ((x_ltr - x_ref) - shift).abs() <= tol && ((x_bidi - x_ref) - shift).abs() <= tol,
        "dispDef=1 defJc=left lMargin=720 should shift both LTR and bidi to physical left + 36pt: {xs:?}"
    );
}

fn measure_run_border_step(mid_runs: &str) -> (Length, Length) {
    let ppr =
        r#"<w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr>"#;
    let body = format!(
        concat!(
            r#"<w:p>{ppr}<w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t>A</w:t></w:r></w:p>"#,
            r#"<w:p>{ppr}{mid}</w:p>"#,
            r#"<w:p>{ppr}<w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t>C</w:t></w:r></w:p>"#,
            r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#,
        ),
        ppr = ppr,
        mid = mid_runs,
    );
    let bytes = crate::testing::docx(&body).zip().unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let list = crate::layout(
        &package,
        (&super::testing::Fake, &crate::ArtPictures::new()),
        &crate::Options::default(),
    )
    .unwrap()
    .value;
    let ys: Vec<Length> = list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            f_office_paint::Item::Glyphs(g) => g.glyphs.first().map(|gl| gl.y),
            _ => None,
        })
        .fold(Vec::new(), |mut acc, y| {
            if acc.last().copied() != Some(y) {
                acc.push(y);
            }
            acc
        });
    assert_eq!(ys.len(), 3, "expected 3 lines, got {ys:?}");
    (ys[1] - ys[0], ys[2] - ys[1])
}

#[test]
fn leading_whitespace_character_bordered_runs_add_zero_line_height() {
    let bdr = r#"<w:bdr w:val="single" w:sz="24" w:space="0" w:color="auto"/>"#;
    let plain_step =
        measure_run_border_step(r#"<w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t>x</w:t></w:r>"#);
    let expanded = measure_run_border_step(&format!(
        r#"<w:r><w:rPr><w:sz w:val="24"/>{bdr}</w:rPr><w:t xml:space="preserve">x </w:t></w:r>"#
    ));
    assert!(expanded.0 > plain_step.0 && expanded.1 > plain_step.1);
    for text in ["  x ", " x", "\u{00A0}x", "\u{3000}x", " Hello World"] {
        let step = measure_run_border_step(&format!(
            r#"<w:r><w:rPr><w:sz w:val="24"/>{bdr}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#
        ));
        assert_eq!(
            step, plain_step,
            "leading whitespace {text:?} should add 0 pt"
        );
    }
    let same_rpr = measure_run_border_step(&format!(
        r#"<w:r><w:rPr><w:sz w:val="24"/>{bdr}</w:rPr><w:t xml:space="preserve"> </w:t></w:r><w:r><w:rPr><w:sz w:val="24"/>{bdr}</w:rPr><w:t>x</w:t></w:r>"#
    ));
    assert_eq!(same_rpr, plain_step);
    let default_ea_joined = measure_run_border_step(&format!(
        r#"<w:r><w:rPr><w:sz w:val="24"/>{bdr}</w:rPr><w:t xml:space="preserve"> 漢字</w:t></w:r>"#
    ));
    assert_eq!(default_ea_joined, plain_step);
    let ideo = '\u{3000}';
    let ea_same_side = measure_run_border_step(&format!(
        r#"<w:r><w:rPr><w:rFonts w:ascii="SimSun" w:hAnsi="SimSun" w:eastAsia="SimSun"/><w:sz w:val="24"/>{bdr}</w:rPr><w:t xml:space="preserve">{ideo}漢字</w:t></w:r>"#
    ));
    assert_eq!(ea_same_side, plain_step);
}

#[test]
fn leading_whitespace_character_bordered_runs_split_at_run_boundaries() {
    let bdr = r#"<w:bdr w:val="single" w:sz="24" w:space="0" w:color="auto"/>"#;
    let expanded = measure_run_border_step(&format!(
        r#"<w:r><w:rPr><w:sz w:val="24"/>{bdr}</w:rPr><w:t xml:space="preserve">x </w:t></w:r>"#
    ));
    let cases = [
        format!(
            r#"<w:r><w:rPr><w:sz w:val="24"/>{bdr}</w:rPr><w:t xml:space="preserve"> </w:t></w:r><w:r><w:rPr><w:b/><w:sz w:val="24"/>{bdr}</w:rPr><w:t>x</w:t></w:r>"#
        ),
        format!(
            r#"<w:r><w:rPr><w:sz w:val="24"/>{bdr}</w:rPr><w:tab/></w:r><w:r><w:rPr><w:sz w:val="24"/>{bdr}</w:rPr><w:t>x</w:t></w:r>"#
        ),
        format!(
            r#"<w:r><w:rPr><w:sz w:val="24"/><w:shd w:val="clear" w:color="auto" w:fill="FFFF00"/>{bdr}</w:rPr><w:t xml:space="preserve"> </w:t></w:r><w:r><w:rPr><w:sz w:val="24"/>{bdr}</w:rPr><w:t>x</w:t></w:r>"#
        ),
        format!(
            r#"<w:r><w:rPr><w:sz w:val="24"/><w:lang w:val="en-US"/>{bdr}</w:rPr><w:t xml:space="preserve"> </w:t></w:r><w:r><w:rPr><w:sz w:val="24"/><w:lang w:val="fr-FR"/>{bdr}</w:rPr><w:t>x</w:t></w:r>"#
        ),
        format!(
            r#"<w:r><w:rPr><w:sz w:val="24"/><w:noProof/>{bdr}</w:rPr><w:t xml:space="preserve"> </w:t></w:r><w:r><w:rPr><w:sz w:val="24"/>{bdr}</w:rPr><w:t>x</w:t></w:r>"#
        ),
        format!(
            r#"<w:r w:rsidR="00112233"><w:rPr><w:sz w:val="24"/>{bdr}</w:rPr><w:t xml:space="preserve"> </w:t></w:r><w:r w:rsidR="00445566"><w:rPr><w:sz w:val="24"/>{bdr}</w:rPr><w:t>x</w:t></w:r>"#
        ),
        format!(
            r#"<w:r><w:rPr><w:rFonts w:ascii="SimSun" w:hAnsi="SimSun" w:eastAsia="SimSun"/><w:sz w:val="24"/>{bdr}</w:rPr><w:t xml:space="preserve"> 漢字</w:t></w:r>"#
        ),
    ];
    for xml in &cases {
        assert_eq!(measure_run_border_step(xml), expanded);
    }
}

/// The baselines in dots of the glyphs `x`, `y` and `z` of a header whose first paragraph
/// holds `x`, and whose second holds `y`, a break of the kind `kind` and `z`, with the quirk
/// `breaks`, and how many glyphs of each the first page shows.
fn header_break_places(
    kind: &str,
    breaks: crate::quirks::HeaderFooterBreak,
) -> Vec<(char, usize, Option<i64>)> {
    use super::testing::{NORMAL, find_all, on_base_with, pass_with};
    let header = format!(
        r#"<w:p><w:r><w:t>x</w:t></w:r></w:p><w:p><w:r><w:t>y</w:t><w:br w:type="{kind}"/><w:t>z</w:t></w:r></w:p>"#
    );
    let target = on_base_with(|p| p.with_variant(breaks));
    let numbering = crate::numbering::Numbering::default();
    let list = pass_with("<w:p/>", (NORMAL, None), Some(&header), numbering, target).list;
    ['x', 'y', 'z']
        .into_iter()
        .map(|ch| {
            let on_first: Vec<i64> = find_all(&list, ch)
                .into_iter()
                .filter(|(page, _, _)| *page == 0)
                .map(|(_, _, y)| y)
                .collect();
            (ch, on_first.len(), on_first.first().copied())
        })
        .collect()
}

#[test]
fn a_header_break_ends_its_line_on_a_target_that_starts_no_page_at_it() {
    use crate::quirks::HeaderFooterBreak;
    for kind in ["page", "column"] {
        let places = header_break_places(kind, HeaderFooterBreak::EndsLine);
        let baselines: Vec<i64> = places.iter().filter_map(|place| place.2).collect();
        assert!(
            places.iter().all(|place| place.1 == 1),
            "{kind}: {places:?}"
        );
        assert!(
            baselines.is_sorted() && baselines.len() == 3,
            "{kind}: {places:?}"
        );
        assert!(
            baselines.windows(2).all(|pair| pair[0] < pair[1]),
            "{kind}: {places:?}"
        );
    }
}

#[test]
fn a_header_break_drops_the_lines_before_it_on_a_target_that_paginates_the_story() {
    use crate::quirks::HeaderFooterBreak;
    for kind in ["page", "column"] {
        let places = header_break_places(kind, HeaderFooterBreak::Paginates);
        let shown: Vec<char> = places
            .iter()
            .filter(|place| place.1 > 0)
            .map(|place| place.0)
            .collect();
        assert_eq!(shown, ['z'], "{kind}");
    }
}

#[test]
fn en_em_four_per_em_and_ideographic_spaces_size_a_line_only_alone() {
    use super::testing::{NORMAL, find, lay_out};
    // A 24 pt run before 10 pt text: the space, the en, em and four-per-em spaces and the
    // ideographic space leave the line as tall as the text alone; a no-break, thin or figure
    // space, like a letter, makes it as tall as the 24 pt run.
    let x_after = |lead: char| {
        let body = format!(
            r#"<w:p><w:r><w:rPr><w:sz w:val="48"/></w:rPr><w:t xml:space="preserve">{lead}</w:t></w:r><w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:t>X</w:t></w:r></w:p>"#
        );
        find(&lay_out(&body, NORMAL, None), 'X').2
    };
    let alone = find(
        &lay_out(
            r#"<w:p><w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:t>X</w:t></w:r></w:p>"#,
            NORMAL,
            None,
        ),
        'X',
    )
    .2;
    for space in [' ', '\u{2002}', '\u{2003}', '\u{2005}', '\u{3000}'] {
        assert_eq!(x_after(space), alone, "{space:?}");
    }
    for glyph in ['\u{00A0}', '\u{2009}', '\u{2007}', 'A'] {
        assert!(x_after(glyph) > alone, "{glyph:?}");
    }
}

#[test]
fn the_en_spaces_of_a_form_field_blank_size_their_line() {
    use super::testing::{NORMAL, find, lay_out};
    // Five 24 pt en spaces before 10 pt text make the line as tall as 24 pt text inside the
    // result of a text form field (`FORMTEXT`), and leave it as tall as the text outside a
    // field or inside the result of another field.
    let x_after = |lead: &str| {
        let body =
            format!(r#"<w:p>{lead}<w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:t>X</w:t></w:r></w:p>"#);
        find(&lay_out(&body, NORMAL, None), 'X').2
    };
    let blank = "<w:r><w:rPr><w:sz w:val=\"48\"/></w:rPr><w:t>\u{2002}\u{2002}\u{2002}\u{2002}\u{2002}</w:t></w:r>";
    let in_field = |code: &str| {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{blank}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        )
    };
    let alone = x_after("");
    let letter = x_after(r#"<w:r><w:rPr><w:sz w:val="48"/></w:rPr><w:t>A</w:t></w:r>"#);
    assert_eq!(x_after(&in_field("FORMTEXT")), letter);
    assert_eq!(x_after(blank), alone);
    assert_eq!(x_after(&in_field(r#"QUOTE "x""#)), alone);
}

/// A phonetic guide (`w:ruby`) of the guide text `guide` at `guide_size` half-points, raised
/// `raise` half-points, aligned as `align`, over the base text `base` at `base_size`
/// half-points.
fn ruby_xml(
    align: &str,
    (guide, guide_size, raise): (&str, u32, u32),
    (base, base_size): (&str, u32),
) -> String {
    format!(
        r#"<w:r><w:ruby><w:rubyPr><w:rubyAlign w:val="{align}"/><w:hps w:val="{guide_size}"/><w:hpsRaise w:val="{raise}"/><w:hpsBaseText w:val="{base_size}"/></w:rubyPr><w:rt><w:r><w:rPr><w:sz w:val="{guide_size}"/></w:rPr><w:t>{guide}</w:t></w:r></w:rt><w:rubyBase><w:r><w:rPr><w:sz w:val="{base_size}"/></w:rPr><w:t>{base}</w:t></w:r></w:rubyBase></w:ruby></w:r>"#
    )
}

#[test]
fn a_phonetic_guide_raises_its_guide_text_and_sizes_its_line_as_a_raised_run() {
    use super::testing::{NORMAL, find, lay_out};
    // A 10 pt guide raised 12 pt over 20 pt base text stands where the same text stands in a
    // run raised 12 pt (`w:position`) after the base text, and the line and the paragraph after
    // it are as with that run. Aligned left, the guide text starts where the base text starts.
    let ruby = format!(
        r"<w:p>{}</w:p><w:p><w:r><w:t>N</w:t></w:r></w:p>",
        ruby_xml("left", ("g", 20, 24), ("AB", 40))
    );
    let twin = r#"<w:p><w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>AB</w:t></w:r><w:r><w:rPr><w:position w:val="24"/><w:sz w:val="20"/></w:rPr><w:t>g</w:t></w:r></w:p><w:p><w:r><w:t>N</w:t></w:r></w:p>"#;
    let (ruby, twin) = (lay_out(&ruby, NORMAL, None), lay_out(twin, NORMAL, None));
    assert_eq!(find(&ruby, 'A'), find(&twin, 'A'));
    assert_eq!(find(&ruby, 'N'), find(&twin, 'N'));
    assert_eq!(find(&ruby, 'g').2, find(&twin, 'g').2);
    assert_eq!(find(&ruby, 'g').1, find(&ruby, 'A').1);
}

#[test]
fn a_phonetic_guide_sizes_its_guide_text_by_its_guide_size() {
    use super::testing::{NORMAL, find, lay_out};
    // Word draws the guide text at the guide's size (`w:hps`), whatever size its runs set: a
    // guide whose run sets 20 pt under a 10 pt guide size lays out as one whose run sets 10 pt.
    let sized = |run_size: u32| {
        format!(
            r#"<w:p><w:r><w:ruby><w:rubyPr><w:rubyAlign w:val="left"/><w:hps w:val="20"/><w:hpsRaise w:val="24"/><w:hpsBaseText w:val="40"/></w:rubyPr><w:rt><w:r><w:rPr><w:sz w:val="{run_size}"/><w:szCs w:val="{run_size}"/></w:rPr><w:t>gh</w:t></w:r></w:rt><w:rubyBase><w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>AB</w:t></w:r></w:rubyBase></w:ruby></w:r></w:p><w:p><w:r><w:t>N</w:t></w:r></w:p>"#
        )
    };
    let (own, guide) = (
        lay_out(&sized(40), NORMAL, None),
        lay_out(&sized(20), NORMAL, None),
    );
    for letter in ['g', 'h', 'A', 'N'] {
        assert_eq!(find(&own, letter), find(&guide, letter), "{letter}");
    }
}

#[test]
fn the_narrower_text_of_a_phonetic_guide_spreads_over_the_wider_one() {
    use super::testing::{NORMAL, find, lay_out};
    let x =
        |body: &str, ch: char| find(&lay_out(&format!("<w:p>{body}</w:p>"), NORMAL, None), ch).1;
    let run = |text: &str, size: u32| {
        format!(r#"<w:r><w:rPr><w:sz w:val="{size}"/></w:rPr><w:t>{text}</w:t></w:r>"#)
    };
    let left = x(&run("A", 40), 'A');
    let base_ab = x(&(run("AB", 40) + &run("X", 40)), 'X') - left;
    let base_a = x(&(run("A", 40) + &run("X", 40)), 'X') - left;
    let guide_g = x(&(run("g", 20) + &run("X", 40)), 'X') - left;
    let guide_ggggg = x(&(run("ggggg", 20) + &run("X", 40)), 'X') - left;
    // `distributeSpace`: one guide letter over a wider base text stands in its middle, and the
    // text after the guide follows the base text.
    let narrow = ruby_xml("distributeSpace", ("g", 20, 24), ("AB", 40)) + &run("X", 40);
    assert_eq!(x(&narrow, 'g') - x(&narrow, 'A'), (base_ab - guide_g) / 2);
    assert_eq!(x(&narrow, 'X'), left + base_ab);
    // A guide text wider than its base text: one base letter stands in the middle of the
    // guide text, which starts where the guide starts, and the text after the guide follows
    // the guide text, whatever the alignment.
    for align in ["distributeSpace", "center", "right"] {
        let wide = ruby_xml(align, ("ggggg", 20, 24), ("A", 40)) + &run("X", 40);
        assert_eq!(x(&wide, 'A') - left, (guide_ggggg - base_a) / 2, "{align}");
        assert_eq!(x(&wide, 'g'), left, "{align}");
        assert_eq!(x(&wide, 'X'), left + guide_ggggg, "{align}");
    }
}

#[test]
fn a_line_breaks_before_or_after_a_phonetic_guide_but_not_inside_it() {
    use super::testing::{EAST_ASIAN_FAKE, find_all, lay_out};
    // East Asian text breaks between any two letters; the letters of a guide's base text stay
    // on one line, wherever the guide falls in the line.
    let styles = format!(
        r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:eastAsia="{EAST_ASIAN_FAKE}"/><w:lang w:eastAsia="ja-JP"/></w:rPr></w:rPrDefault></w:docDefaults>"#
    );
    let mut broken = 0;
    for lead in 1..120 {
        let body = format!(
            r"<w:p><w:r><w:t>{}</w:t></w:r>{}<w:r><w:t>字字字字</w:t></w:r></w:p>",
            "字".repeat(lead),
            ruby_xml(
                "distributeSpace",
                ("かかかかかかかか", 10, 20),
                ("漢漢漢漢", 20)
            )
        );
        let list = lay_out(&body, &styles, None);
        let lines = find_all(&list, '漢');
        assert!(
            lines.iter().all(|at| at.2 == lines[0].2),
            "{lead}: {lines:?}"
        );
        let first = find_all(&list, '字');
        if first.iter().any(|at| at.2 != first[0].2) {
            broken += 1;
        }
    }
    assert!(broken > 0, "the paragraph never breaks");
}

#[test]
fn the_base_text_and_the_guide_text_of_a_phonetic_guide_fit_their_widths_apart() {
    use super::testing::{NORMAL, find, lay_out};
    // Base and guide text name the same 42 pt fit width with the same identifier (`w:id`): each
    // fits it on its own, so that both end where the guide ends, 42 pt after it starts.
    let fit = r#"<w:fitText w:val="840" w:id="7"/>"#;
    let body = format!(
        r#"<w:p><w:r><w:ruby><w:rubyPr><w:rubyAlign w:val="distributeSpace"/><w:hps w:val="14"/><w:hpsRaise w:val="26"/><w:hpsBaseText w:val="28"/></w:rubyPr><w:rt><w:r><w:rPr><w:spacing w:val="140"/><w:sz w:val="14"/>{fit}</w:rPr><w:t>abc</w:t></w:r></w:rt><w:rubyBase><w:r><w:rPr><w:spacing w:val="140"/><w:sz w:val="28"/>{fit}</w:rPr><w:t>D</w:t></w:r><w:r><w:rPr><w:sz w:val="28"/>{fit}</w:rPr><w:t>E</w:t></w:r></w:rubyBase></w:ruby></w:r><w:r><w:rPr><w:sz w:val="28"/></w:rPr><w:t>X</w:t></w:r></w:p>"#
    );
    let list = lay_out(&body, NORMAL, None);
    let left = find(&list, 'D').1;
    let at = |ch: char| find(&list, ch).1 - left;
    let point = Length::UNITS_PER_POINT;
    // The fake face's letters are half an em wide: 7 pt for the base text, 3.5 pt for the guide.
    assert_eq!(at('a'), 0);
    assert_eq!(at('E') + 7 * point, 42 * point);
    assert_eq!(at('c') + 7 * point / 2, 42 * point);
    assert_eq!(at('X'), 42 * point);
}

#[test]
fn a_phonetic_guide_wider_than_its_line_stays_whole() {
    use super::testing::{NORMAL, find_all, lay_out};
    // Sixty 20 pt base letters are wider than the 6.5 inch line: the guide stays on one line
    // and runs past its end, as a fitted span does, instead of breaking between its letters.
    let body = format!(
        "<w:p>{}</w:p>",
        ruby_xml("left", ("g", 20, 24), (&"A".repeat(60), 40))
    );
    let list = lay_out(&body, NORMAL, None);
    let letters = find_all(&list, 'A');
    assert_eq!(letters.len(), 60);
    assert!(letters.iter().all(|at| at.2 == letters[0].2), "{letters:?}");
}

#[test]
fn justified_last_glyph_with_character_spacing_moves_by_trailing_space() {
    use super::testing::{Fake, NORMAL, find_all, pass_on};
    use crate::grid::{Advances, Device};
    use crate::layout::EarlierPass;
    use crate::numbering::Numbering;
    use crate::profile::Profile;
    use crate::quirks::{AlignedEnds, DeviceAdvance, SpacedLastGlyph};
    use crate::text::ShaperSettings;

    let advances = Advances::RightEdge {
        bias: Length::from_units(127),
        limit: Length::from_units(4_572),
        segment: Length::from_units(1_024 * 3_048),
        point_steps: std::num::NonZeroU32::new(1_024),
        start: f_office_paint::WriterOffset::NONE,
    };
    let on_dots = Profile::base()
        .with_variant(DeviceAdvance::ExtrasOnTheirOwn)
        .with_variant(AlignedEnds::OnDots)
        .with_variant(SpacedLastGlyph::EdgeLimit);
    let exact = on_dots
        .with_variant(AlignedEnds::Exact)
        .with_variant(SpacedLastGlyph::StepsPlace);
    let dot = Device::of(600, &on_dots.quirks()).unwrap().dots(1).units();
    let text = "words ".repeat(30);

    for spacing in [-3_i32, 9_i32] {
        let mut moved = 0usize;
        for right_ind in (0..360).step_by(12) {
            let body = format!(
                r#"<w:p><w:pPr><w:jc w:val="both"/><w:ind w:right="{right_ind}"/></w:pPr><w:r><w:rPr><w:sz w:val="24"/><w:spacing w:val="{spacing}"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
            );
            let run = |p: &Profile| {
                let quirks = p.quirks();
                let device = Device::of(600, &quirks).unwrap().with_advances(advances);
                let shaper = ShaperSettings::base_with(|_| p.clone());
                let fonts = (&Fake as &dyn crate::Fonts, shaper);
                let list = pass_on(
                    &body,
                    (NORMAL, Some(15)),
                    None,
                    Numbering::default(),
                    (device, quirks, EarlierPass::default()),
                    &fonts,
                )
                .list;
                let ds = find_all(&list, 's');
                let rs = find_all(&list, 'd');
                let first_y = ds[0].2;
                let last_d = ds
                    .into_iter()
                    .filter(|&(_, _, y)| y == first_y)
                    .map(|(_, x, _)| x)
                    .next_back()
                    .expect("line 1 last s");
                let last_r = rs
                    .into_iter()
                    .filter(|&(_, _, y)| y == first_y)
                    .map(|(_, x, _)| x)
                    .next_back()
                    .expect("line 1 last d");
                (last_r, last_d)
            };
            let (r_dots, d_dots) = run(&on_dots);
            let (r_ex, d_ex) = run(&exact);
            assert_eq!(r_dots, r_ex, "right_ind={right_ind}, spacing={spacing}");
            let diff = d_dots - d_ex;
            if diff != 0 {
                assert!(
                    diff.abs() >= dot * 3 / 4 && diff.abs() <= dot * 5 / 4,
                    "expected ~1-dot move for right_ind={right_ind}, spacing={spacing}, got {diff}"
                );
                moved += 1;
            }
        }
        assert!(
            moved > 0,
            "expected at least one trailing-space move for w:spacing={spacing}"
        );
    }
}

#[test]
fn drawn_line_number_resets_text_piece_count_on_next_line() {
    use super::testing::passes_mode;
    use crate::grid::ObjectStart;

    // 700 letters in Fake 10 pt (5 pt/glyph, 6.5 in = 468 pt -> 93 glyphs/line -> 8 lines).
    let text = "a".repeat(700);
    let piece_splits = |body: &str| -> Vec<usize> {
        let pass = passes_mode(body, Some(15));
        let mut pos = 0;
        let mut splits = Vec::new();
        for line in &pass.lines {
            for glyph in &line.drawn {
                if glyph.object_start == Some(ObjectStart::Piece) {
                    splits.push(pos);
                }
                pos += 1;
            }
        }
        splits
    };

    // countBy=1 without suppressLineNumbers: every line draws a number and resets the next
    // line's piece counter, so no 256-char split occurs on 93-char lines.
    let c1_norm = format!(
        r#"<w:p><w:r><w:t>{text}</w:t></w:r></w:p><w:sectPr><w:lnNumType w:countBy="1"/></w:sectPr>"#
    );
    assert_eq!(piece_splits(&c1_norm), Vec::<usize>::new());

    // countBy=1 with <w:suppressLineNumbers/>: no number is drawn, so 256 and 512 split.
    let c1_sup = format!(
        r#"<w:p><w:pPr><w:suppressLineNumbers/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p><w:sectPr><w:lnNumType w:countBy="1"/></w:sectPr>"#
    );
    assert_eq!(piece_splits(&c1_sup), vec![256, 512]);

    // countBy=5 with start=3: draws "5" on line 2 (ending at 2 * 93 = 186), resetting line 3
    // so the split shifts from 256 to 186 + 256 = 442 (and no split at 256 or 512).
    let c5_s3 = format!(
        r#"<w:p><w:r><w:t>{text}</w:t></w:r></w:p><w:sectPr><w:lnNumType w:countBy="5" w:start="3"/></w:sectPr>"#
    );
    let splits = piece_splits(&c5_s3);
    assert_eq!(splits.len(), 1, "expected one reset split, got {splits:?}");
    assert!(
        splits[0] > 400 && splits[0] < 480,
        "expected split at end(line 2) + 256, got {splits:?}"
    );
}
