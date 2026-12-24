//! Drawings that float: their places in their areas, and the wraps that the lines of the body
//! go round, on the page of their anchor or of the header.

use f_office_paint::DisplayList;
use f_office_units::Length;
use f_office_warnings::Name;

use super::{Size, areas, place, sized};
use crate::body::{Section, Sections};
use crate::chart::{Chart, Columns, Title};
use crate::floating::{Floating, PageArea, Position, Relative};
use crate::layout::testing::{
    AnchoredShape, Fake, NORMAL, SQUARE_WRAP, ShapeText, base_context, du, filler, find, find_all,
    kept, lay_out_with_header, on_base, on_base_with, p, pages, pass_with, pass_with_header,
    passes, shape_top, x_du,
};
use crate::layout::{Layout, SectionLayout};
use crate::ns::{A, WP, WPS};
use crate::numbering::Numbering;
use crate::profile::Profile;
use crate::props::Align;
use crate::quirks::{
    AlignedEffectTop, AreaShare, BlockedLines, BoxLastLine, BoxOutlineLeft, BoxTextTop,
    LineWrapBand, PolygonPlace, PolygonWrap, ShareSize, StepEnd, VmlAlignedBox, VmlBoxOutline,
};
use crate::styles::{FontTable, Settings, Styles, Theme};
use crate::text::{Shaper, ShaperSettings};
use crate::{Drawing, Reason, Warning};

fn units(units: i64) -> Length {
    Length::from_units(units)
}

#[test]
fn places_drawings_in_their_areas() {
    let quirks = Profile::base().quirks();
    let page = areas(units(1000), units(100), units(50));
    let span = |start, end| (units(start), units(end));
    assert_eq!(
        (page.page, page.text, page.start_margin, page.end_margin),
        (span(0, 1000), span(100, 950), span(0, 100), span(950, 1000))
    );
    let at = |from, offset, align: Option<Align>| {
        let position = Position {
            from,
            offset: units(offset),
            align,
            share: None,
        };
        place(
            &quirks,
            position,
            (units(20), Length::ZERO, Length::ZERO),
            Length::ZERO,
            &page,
            units(300),
            false,
        )
    };
    // A share of the area wins over the offset: 4.5% of the page, and 10% of the margins.
    // A share whose part of the area does not fit in a length places by the offset.
    let share = |from, share| Position {
        from,
        offset: units(7),
        align: None,
        share: Some(share),
    };
    let sized = (units(20), Length::ZERO, Length::ZERO);
    let shared = |from, value| {
        place(
            &quirks,
            share(from, value),
            sized,
            Length::ZERO,
            &page,
            units(300),
            false,
        )
    };
    assert_eq!(shared(Relative::Area(PageArea::Page), 4_500), units(45));
    assert_eq!(shared(Relative::Area(PageArea::Margin), 10_000), units(185));
    assert_eq!(shared(Relative::Area(PageArea::Page), i64::MAX), units(7));
    let cases = [
        (Relative::Area(PageArea::Page), 30, None, 30),
        (Relative::Area(PageArea::Margin), 30, None, 130),
        (Relative::Area(PageArea::Margin), 0, Some(Align::Start), 100),
        (
            Relative::Area(PageArea::Margin),
            0,
            Some(Align::Center),
            515,
        ),
        (Relative::Area(PageArea::Margin), 0, Some(Align::End), 930),
        (
            Relative::Area(PageArea::StartMargin),
            0,
            Some(Align::Center),
            40,
        ),
        (
            Relative::Area(PageArea::EndMargin),
            0,
            Some(Align::End),
            980,
        ),
        (Relative::Area(PageArea::EndMargin), 7, None, 957),
        (Relative::Paragraph, 30, None, 330),
        (Relative::Paragraph, 0, Some(Align::End), 300),
    ];
    for (from, offset, align, expected) in cases {
        assert_eq!(
            at(from, offset, align),
            units(expected),
            "{from:?} {offset} {align:?}"
        );
    }
}

#[test]
fn places_a_drawing_by_a_share_of_its_area_as_the_target_takes_it() {
    let page = areas(units(1000), units(100), units(50));
    let share = Position {
        from: Relative::Area(PageArea::Page),
        offset: units(7),
        align: None,
        share: Some(4_567),
    };
    let at = |quirks: &crate::quirks::Quirks| {
        place(
            quirks,
            share,
            (units(20), Length::ZERO, Length::ZERO),
            Length::ZERO,
            &page,
            units(300),
            false,
        )
    };
    // A share that is not a whole tenth of a percent: 4.567% of the page, 45.67, is 46 as
    // written; the target that cuts shares to whole tenths takes 4.5%.
    let base = Profile::base();
    assert_eq!(at(&base.quirks()), units(46));
    assert_eq!(
        at(&base.with_variant(AreaShare::WholeTenths).quirks()),
        units(45)
    );
}

#[test]
fn sizes_a_drawing_by_a_share_of_its_area_as_the_target_takes_it() {
    let twip = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
    let horizontal = areas(twip(12_240), twip(1_440), twip(1_440));
    let vertical = areas(twip(15_840), twip(1_440), twip(1_440));
    let drawing = Floating {
        width: twip(100),
        height: twip(100),
        relative_width: Some((PageArea::Page, 10_784)),
        relative_height: Some((PageArea::Margin, 7_613)),
        ..Floating::default()
    };
    // 10.784% of a page 12,240 twips wide is 1,319.96 twips, and 7.613% of the 12,960 twips
    // between the margins 986.64 twips. The target that cuts shares to whole tenths and puts
    // the size on the nearest whole twip takes 10.7%, 1,309.68 twips, as 1,310, and 7.6%,
    // 984.96 twips, as 985.
    let base = Profile::base();
    let (exact, _) = sized(&base.quirks(), &drawing, &horizontal, &vertical);
    let part = |twips: i64, share: i64| {
        twip(twips)
            .checked_mul(share)
            .map(|part| part.div_toward_zero(f_office_units::scale::DRAWING_WHOLE))
    };
    assert_eq!(
        (Some(exact.width), Some(exact.height)),
        (part(12_240, 10_784), part(12_960, 7_613))
    );
    let word = base
        .with_variant(AreaShare::WholeTenths)
        .with_variant(ShareSize::NearestTwip)
        .quirks();
    let (rounded, _) = sized(&word, &drawing, &horizontal, &vertical);
    assert_eq!((rounded.width, rounded.height), (twip(1_310), twip(985)));
}

#[test]
fn aligns_a_drawing_with_its_effect_extent() {
    let quirks = Profile::base().quirks();
    let page = areas(units(1000), units(100), units(50));
    // An effect extent of 4 at the left and 10 at the right aligns with the box: the box
    // starts 4 in, ends 10 short of the end, and is centered with them.
    let aligned = |align| Position {
        from: Relative::Area(PageArea::Margin),
        offset: Length::ZERO,
        align: Some(align),
        share: None,
    };
    let effect = (units(20), units(4), units(10));
    let at = |align| {
        place(
            &quirks,
            aligned(align),
            effect,
            Length::ZERO,
            &page,
            units(300),
            false,
        )
    };
    assert_eq!(at(Align::Start), units(104));
    assert_eq!(at(Align::End), units(920));
    assert_eq!(at(Align::Center), units(512));
}

#[test]
fn centers_vml_drawings_on_whole_twips_and_drawingml_on_half_twips() {
    let quirks = Profile::base().quirks();
    let twip = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
    let vertical = areas(twip(15_840), twip(1_440), twip(1_440));
    let horizontal = areas(twip(12_240), twip(1_440), twip(1_440));
    let center = Position {
        from: Relative::Area(PageArea::Margin),
        offset: Length::ZERO,
        align: Some(Align::Center),
        share: None,
    };
    let odd = (twip(2_001), Length::ZERO, Length::ZERO);
    // VML floors odd-twip centering to whole twips (1440 + 5479 = 6919 tw, 1440 + 3679 = 5119 tw).
    assert_eq!(
        place(
            &quirks,
            center,
            odd,
            Length::ZERO,
            &vertical,
            Length::ZERO,
            true
        ),
        twip(6_919)
    );
    assert_eq!(
        place(
            &quirks,
            center,
            odd,
            Length::ZERO,
            &horizontal,
            Length::ZERO,
            true
        ),
        twip(5_119)
    );
    // DrawingML keeps half-twips (6919.5 tw, 5119.5 tw).
    let half_twip = Length::UNITS_PER_TWIP / 2;
    assert_eq!(
        place(
            &quirks,
            center,
            odd,
            Length::ZERO,
            &vertical,
            Length::ZERO,
            false
        ),
        Length::from_units(6_919 * Length::UNITS_PER_TWIP + half_twip)
    );
    assert_eq!(
        place(
            &quirks,
            center,
            odd,
            Length::ZERO,
            &horizontal,
            Length::ZERO,
            false
        ),
        Length::from_units(5_119 * Length::UNITS_PER_TWIP + half_twip)
    );
}

#[test]
fn breaks_a_line_that_goes_to_the_next_page_beside_the_headers_drawing() {
    // A box with square wrap in the header, from 306 pt to 450 pt across and from the top
    // margin down half an inch: the body lines at the top of each page go round it, left of
    // it and on right of it.
    let shape = AnchoredShape {
        across: ("page", 3_886_200),
        down: ("page", 914_400),
        size: (1_828_800, 457_200),
        wrap: SQUARE_WRAP,
        outline: None,
        text: None,
    };
    let header = format!("<w:p><w:r>{}</w:r></w:p>", shape.drawing());
    // The filler ends page 1, so the long paragraph starts at the top of page 2.
    let words = vec!["zz"; 80].join(" ");
    let body = filler(64) + &p(&words);
    let list = lay_out_with_header(&body, NORMAL, None, Some(&header));
    let on_two: Vec<(usize, i64, i64)> = find_all(&list, 'z')
        .into_iter()
        .filter(|g| g.0 == 1)
        .collect();
    let first = on_two.iter().map(|g| g.2).min().unwrap();
    let point = f_office_units::Length::from_points(1).unwrap().units();
    let line: Vec<i64> = on_two
        .iter()
        .filter(|g| g.2 == first)
        .map(|g| g.1)
        .collect();
    assert!(line.iter().any(|&x| x < 306 * point));
    assert!(line.iter().any(|&x| x >= 450 * point));
    assert!(
        !line
            .iter()
            .any(|&x| (306 * point..450 * point).contains(&x))
    );
}

/// Lines of exact 18 pt, of which 36 fill the body of 648 pt.
const EXACT_18: &str = r#"<w:pPr><w:spacing w:line="360" w:lineRule="exact"/></w:pPr>"#;

/// A body for the wraps that move their anchor: `lines` paragraphs of 59 glyphs, which take
/// one line of the body and two lines in its left half; then the paragraph "x", which anchors
/// a box with the wrap element `wrap`, 234 pt wide and 72 pt high at the top of the body's
/// right half, measured from the page; then the paragraph "y".
fn body_with_a_box_at_the_page_top(lines: usize, wrap: &str) -> String {
    let words = ["qqqq"; 12].join(" ");
    let text = |text: &str| format!("<w:p>{EXACT_18}<w:r><w:t>{text}</w:t></w:r></w:p>");
    let shape = AnchoredShape {
        across: ("page", 3_886_200),
        down: ("page", 914_400),
        size: (2_971_800, 914_400),
        wrap,
        outline: None,
        text: None,
    };
    let anchor = format!(
        "<w:p>{EXACT_18}<w:r>{}</w:r><w:r><w:t>x</w:t></w:r></w:p>",
        shape.drawing()
    );
    (0..lines).map(|_| text(&words)).collect::<String>() + &anchor + &text("y")
}

/// The number of lines with the glyph `ch` on the page `page`.
fn lines_on(list: &DisplayList, ch: char, page: usize) -> usize {
    let mut lines: Vec<i64> = find_all(list, ch)
        .iter()
        .filter(|g| g.0 == page)
        .map(|g| g.2)
        .collect();
    lines.sort_unstable();
    lines.dedup();
    lines.len()
}

#[test]
fn keeps_the_wrap_of_a_box_whose_anchor_stays_on_its_page() {
    // 33 paragraphs take 35 lines beside the box, and the anchor is line 36.
    let pass = passes(&body_with_a_box_at_the_page_top(33, SQUARE_WRAP));
    assert_eq!(lines_on(&pass.list, 'q', 0), 35);
    assert_eq!((find(&pass.list, 'x').0, find(&pass.list, 'y').0), (0, 1));
    assert_eq!(pass.wraps.pages().collect::<Vec<_>>(), [0]);
}

#[test]
fn moves_a_box_whose_wrap_pushes_its_anchor_off_the_page() {
    // 34 paragraphs take 36 lines beside the box, so the anchor has no room on the page. The
    // anchor and the box go to the next page, and the first page has no wrap: 34 lines. The
    // anchor does not go back to the room that the first page now has.
    for lines in [34, 35] {
        let pass = passes(&body_with_a_box_at_the_page_top(lines, SQUARE_WRAP));
        assert_eq!(lines_on(&pass.list, 'q', 0), lines);
        let (x, y) = (find(&pass.list, 'x'), find(&pass.list, 'y'));
        // "x" starts the next page, and "y" is the line below it, beside the box.
        assert_eq!((x.0, y.0), (1, 1));
        assert_eq!(y.2 - x.2, du(360));
        assert!(y.1 < 306 * f_office_units::Length::UNITS_PER_POINT);
        assert_eq!(pass.wraps.pages().collect::<Vec<_>>(), [1]);
    }
}

#[test]
fn moves_a_box_with_top_and_bottom_wrap_that_pushes_its_anchor_off_the_page() {
    // The box moves the lines down by four. With 30 paragraphs the anchor is line 35.
    const BAND: &str = "<wp:wrapTopAndBottom/>";
    let pass = passes(&body_with_a_box_at_the_page_top(30, BAND));
    let (below, x) = (find(&pass.list, 'q'), find(&pass.list, 'x'));
    assert_eq!((x.0, x.2 - below.2), (0, du(30 * 360)));
    // With 34 paragraphs it has no room: the first page has no wrap, so its first line lies
    // four lines higher, and the next page has the box and the anchor below it, on line 5.
    let pass = passes(&body_with_a_box_at_the_page_top(34, BAND));
    let top = find(&pass.list, 'q');
    assert_eq!(below.2 - top.2, du(4 * 360));
    let (x, y) = (find(&pass.list, 'x'), find(&pass.list, 'y'));
    assert_eq!((x.0, y.0), (1, 1));
    assert_eq!((x.2 - top.2, y.2 - top.2), (du(4 * 360), du(5 * 360)));
}

/// The baseline of the line "x" of a paragraph that anchors two boxes of the wrap `wrap` at
/// the left of the page: the first one 20 pt below the top margin and 20 pt high, and the
/// second one at the top margin and 18 pt high, one line of the paragraph.
fn line_below_two_boxes(wrap: &str) -> i64 {
    let shape = |down: i64, height: i64| {
        AnchoredShape {
            across: ("page", 0),
            down: ("page", down),
            size: (1_270_000, height),
            wrap,
            outline: None,
            text: None,
        }
        .drawing()
    };
    // 72 pt, the top margin, and 20 pt are 914,400 and 254,000 EMU; 18 pt are 228,600.
    let (lower, upper) = (shape(1_168_400, 254_000), shape(914_400, 228_600));
    let body =
        format!("<w:p>{EXACT_18}<w:r>{lower}</w:r><w:r>{upper}</w:r><w:r><w:t>x</w:t></w:r></w:p>");
    find(&passes(&body).list, 'x').2
}

#[test]
fn moves_a_line_below_a_band_that_its_move_below_a_later_band_takes_it_into() {
    // The line at the top margin runs into the band of the second box and goes below it, 18 pt
    // down, where it runs into the band of the first box, which the list holds before the
    // second. It goes below that one too: 40 pt down.
    let free = line_below_two_boxes("<wp:wrapNone/>");
    let below = line_below_two_boxes("<wp:wrapTopAndBottom/>");
    assert_eq!(below - free, du(40 * 20));
}

#[test]
fn takes_the_drawings_of_a_paragraph_to_the_page_of_its_first_line() {
    // 36 lines fill the page, so the anchor paragraph starts the next page, and its box lies
    // there, also in the first pass.
    let body = body_with_a_box_at_the_page_top(36, SQUARE_WRAP);
    let first = pass_with_header(&body, NORMAL, None, None);
    assert_eq!(first.wraps.pages().collect::<Vec<_>>(), [1]);
    let pass = passes(&body);
    assert_eq!(lines_on(&pass.list, 'q', 0), 36);
    assert_eq!((find(&pass.list, 'x').0, find(&pass.list, 'y').0), (1, 1));
}

/// The run of a text box without insets and without wrap that holds the line "b", 24 pt below
/// its paragraph and 330 pt from the page's left edge.
fn box_below_its_paragraph() -> String {
    let shape = AnchoredShape {
        across: ("page", 4_191_000),
        down: ("paragraph", 304_800),
        size: (1_905_000, 457_200),
        wrap: "<wp:wrapNone/>",
        outline: None,
        text: Some(ShapeText {
            blocks: "<w:p><w:r><w:t>b</w:t></w:r></w:p>",
            body: r#"<wps:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/>"#,
        }),
    };
    format!("<w:r>{}</w:r>", shape.drawing())
}

/// `fill` paragraphs of one line of exactly 18 pt, then a paragraph of exact lines without
/// widow control that holds `runs`, then the paragraph "y".
fn after_lines(fill: usize, runs: &str) -> String {
    const FREE: &str =
        r#"<w:pPr><w:widowControl w:val="0"/><w:spacing w:line="360" w:lineRule="exact"/></w:pPr>"#;
    let line = |text: &str| format!("<w:p>{EXACT_18}<w:r><w:t>{text}</w:t></w:r></w:p>");
    let filler: String = (0..fill).map(|_| line("q")).collect();
    filler + &format!("<w:p>{FREE}{runs}</w:p>") + &line("y")
}

/// The page and the baseline of the box's line "b" and of the line "d", in a layout of `body`
/// in passes.
fn box_and_line(body: &str) -> ((usize, i64), (usize, i64)) {
    let list = passes(body).list;
    let ((b_page, _, b), (d_page, _, d)) = (find(&list, 'b'), find(&list, 'd'));
    ((b_page, b), (d_page, d))
}

#[test]
fn places_a_drawing_from_the_part_of_its_paragraph_on_the_page_of_its_anchor() {
    // The paragraph alone: the box lies 24 pt below its top, at the top of the page.
    let alone = box_and_line(&after_lines(
        0,
        &(box_below_its_paragraph() + "<w:r><w:t>d</w:t></w:r>"),
    ));
    assert_eq!((alone.0.0, alone.1.0), (0, 0));
    // After 34 lines, "a" and "c" end the page and "d", whose run the box's run comes right
    // before, starts the next one. The box lies 24 pt below the top of the paragraph's part
    // there, where it lies when the paragraph starts that page, not below the paragraph's top
    // on the page before.
    let runs = "<w:r><w:t>a</w:t><w:br/><w:t>c</w:t><w:br/></w:r>".to_owned()
        + &box_below_its_paragraph()
        + "<w:r><w:t>d</w:t></w:r>";
    let ((b_page, b), (d_page, d)) = box_and_line(&after_lines(34, &runs));
    assert_eq!((b_page, d_page), (1, 1));
    assert_eq!((b, d), (alone.0.1, alone.1.1));
    // With the box's run before "a", the box stays 24 pt below the paragraph's top.
    let runs =
        box_below_its_paragraph() + "<w:r><w:t>a</w:t><w:br/><w:t>c</w:t><w:br/><w:t>d</w:t></w:r>";
    let ((b_page, b), _) = box_and_line(&after_lines(34, &runs));
    assert_eq!(b_page, 0);
    assert_eq!(b - alone.0.1, du(34 * 360));
}

#[test]
fn keeps_a_leading_page_break_on_a_full_page_before_a_drawing_anchored_after_it() {
    // 36 lines fill the page. The paragraph starts with a page break, which stays on that page
    // without room, and the box anchored after the break lies on the next page with "d", as
    // when the paragraph starts that page.
    let alone = box_and_line(&after_lines(
        0,
        &(box_below_its_paragraph() + "<w:r><w:t>d</w:t></w:r>"),
    ));
    let runs = r#"<w:r><w:br w:type="page"/></w:r>"#.to_owned()
        + &box_below_its_paragraph()
        + "<w:r><w:t>d</w:t></w:r>";
    let ((b_page, b), (d_page, d)) = box_and_line(&after_lines(36, &runs));
    assert_eq!((b_page, d_page), (1, 1));
    assert_eq!((b, d), (alone.0.1, alone.1.1));
}

/// A paragraph that anchors a box as wide as the column, `lines` lines high, one line below
/// the paragraph's top, with square wrap and no distances.
fn above_a_wide_box(lines: i64) -> String {
    let line = 127_000;
    let shape = AnchoredShape {
        across: ("column", 0),
        down: ("paragraph", line),
        size: (5_943_600, lines * line),
        wrap: SQUARE_WRAP,
        outline: None,
        text: None,
    };
    format!("<w:p><w:r>{}<w:t>d</w:t></w:r></w:p>", shape.drawing())
}

#[test]
fn tests_a_chain_below_a_drawing_that_leaves_no_room_beside_it() {
    // The anchor's line is the page's line 41, and the box takes the lines below it. Below
    // a box of 21 lines, the two kept paragraphs fill the page, and the paragraph after them
    // does not fit, so the chain starts the next page.
    let chain = kept("e") + &kept("h") + &p("z");
    let body = filler(40) + &above_a_wide_box(21) + &chain;
    assert_eq!(pages(&body, NORMAL, "dehz"), [0, 1, 1, 1]);
    // Below a box of 20 lines, the chain and its next paragraph fit.
    let body = filler(40) + &above_a_wide_box(20) + &chain;
    assert_eq!(pages(&body, NORMAL, "dehz"), [0, 0, 0, 0]);
}

/// A paragraph "x" of exact 18 pt lines that anchors a box as wide as the page, 30 pt high at
/// the paragraph's top, with the wrap element `wrap` and no distances, then the paragraph "y".
fn blocked_by_a_wide_box(wrap: &str, spacing: &str, height: i64) -> String {
    let shape = AnchoredShape {
        across: ("page", 0),
        down: ("paragraph", 0),
        size: (7_772_400, height),
        wrap,
        outline: None,
        text: None,
    };
    let x = format!(
        "<w:p>{spacing}<w:r>{}</w:r><w:r><w:t>x</w:t></w:r></w:p>",
        shape.drawing()
    );
    x + &format!("<w:p>{spacing}<w:r><w:t>y</w:t></w:r></w:p>")
}

/// A through wrap whose polygon is the box's bounds.
const THROUGH: &str = r#"<wp:wrapThrough wrapText="bothSides"><wp:wrapPolygon edited="0"><wp:start x="0" y="0"/><wp:lineTo x="0" y="21600"/><wp:lineTo x="21600" y="21600"/><wp:lineTo x="21600" y="0"/><wp:lineTo x="0" y="0"/></wp:wrapPolygon></wp:wrapThrough>"#;

/// The baselines in device dots of the lines "x" and "y" of [`blocked_by_a_wide_box`] with a
/// box of `height` EMU under `blocked`.
fn blocked_baselines(
    (wrap, spacing, height): (&str, &str, i64),
    blocked: BlockedLines,
) -> (i64, i64) {
    let target = on_base_with(|p| p.with_variant(blocked));
    let body = blocked_by_a_wide_box(wrap, spacing, height);
    let pass = pass_with(&body, (NORMAL, None), None, Numbering::default(), target);
    (find(&pass.list, 'x').2, find(&pass.list, 'y').2)
}

#[test]
fn moves_a_line_without_room_beside_a_polygon_wrap_in_steps_of_its_height() {
    // The box covers the line's first 30 pt. Below the box the line starts 30 pt down; in steps
    // of its 18 pt it starts 36 pt down. A square wrap keeps the line below the box under both.
    let top = |wrap: &str, blocked: BlockedLines| {
        let (x, y) = blocked_baselines((wrap, EXACT_18, 381_000), blocked);
        assert_eq!(y - x, du(360));
        x
    };
    let below = top(THROUGH, BlockedLines::BelowBox);
    assert_eq!(top(THROUGH, BlockedLines::LineSteps) - below, du(120));
    assert_eq!(top(SQUARE_WRAP, BlockedLines::LineSteps), below);
    assert_eq!(top(SQUARE_WRAP, BlockedLines::BelowBox), below);
}

#[test]
fn stepped_blocked_first_line_includes_space_before_in_each_step() {
    // A 30 pt box (381_000 EMU) with an exact 18 pt line:
    // - before = 0: 2 steps of 18 pt from box top (36 pt down).
    // - before = 3 pt (60 twips): 2 steps of (18 + 3) = 21 pt from box top plus 3 pt before
    //   (45 pt down, +9 pt = +3 * 3 pt below before = 0).
    // - before = 15 pt (300 twips): 1 step of (18 + 15) = 33 pt (> 30 pt) plus 15 pt before
    //   (48 pt down, +12 pt below before = 0).
    let base = blocked_baselines((THROUGH, EXACT_18, 381_000), BlockedLines::LineSteps).0;
    let b3 = blocked_baselines(
        (
            THROUGH,
            r#"<w:pPr><w:spacing w:before="60" w:line="360" w:lineRule="exact"/></w:pPr>"#,
            381_000,
        ),
        BlockedLines::LineSteps,
    )
    .0;
    let b15 = blocked_baselines(
        (
            THROUGH,
            r#"<w:pPr><w:spacing w:before="300" w:line="360" w:lineRule="exact"/></w:pPr>"#,
            381_000,
        ),
        BlockedLines::LineSteps,
    )
    .0;
    assert_eq!(b3 - base, du(180));
    assert_eq!(b15 - base, du(240));
}

/// A through wrap whose polygon covers the box's whole width in its top half and only its right
/// half below, so that its outline leaves the left of the bottom half free.
const THROUGH_OPEN_BOTTOM: &str = r#"<wp:wrapThrough wrapText="bothSides"><wp:wrapPolygon edited="1"><wp:start x="0" y="0"/><wp:lineTo x="0" y="10800"/><wp:lineTo x="10800" y="10800"/><wp:lineTo x="10800" y="21600"/><wp:lineTo x="21600" y="21600"/><wp:lineTo x="21600" y="0"/><wp:lineTo x="0" y="0"/></wp:wrapPolygon></wp:wrapThrough>"#;

/// The baseline in device dots of the line "x" of [`blocked_by_a_wide_box`] with exact lines of
/// 18 pt beside a box of 72 pt with the wrap `wrap`, in steps, under `outline` and `end`.
fn stepped_baseline(wrap: &str, outline: PolygonWrap, end: StepEnd) -> i64 {
    let target = on_base_with(|p| {
        p.with_variant(BlockedLines::LineSteps)
            .with_variant(outline)
            .with_variant(end)
    });
    let body = blocked_by_a_wide_box(wrap, EXACT_18, 914_400);
    let pass = pass_with(&body, (NORMAL, None), None, Numbering::default(), target);
    find(&pass.list, 'x').2
}

/// The ends of the band of a line from 36 to 48 pt down on the outline of a polygon whose left
/// edge runs from its top left corner to its bottom right corner, on a drawing 1,000.4 twips
/// wide and 72 pt high whose corner lies at 100 pt, under `place`, in half-EMUs from the page's
/// left edge.
fn slanted_outline_ends(place: PolygonPlace) -> (i64, i64) {
    let (_, quirks) = on_base_with(|p| p.with_variant(place));
    let point = Length::UNITS_PER_POINT;
    let twip = Length::UNITS_PER_TWIP;
    let corner = (units(100 * point), Length::ZERO);
    let grid = super::decisions::polygon_grid(&quirks);
    let polygon = [(0, 0), (21_600, 0), (21_600, 21_600), (0, 0)];
    let size = (units(1_000 * twip + 508), units(72 * point));
    let outline = super::Outline::on_page(&polygon, corner, size, grid);
    let (left, right) = outline
        .across((units(36 * point), units(48 * point)))
        .unwrap_or_default();
    (left.units(), right.units())
}

#[test]
fn puts_a_polygon_on_whole_twips_of_the_drawing_size_in_whole_twips() {
    // Exact: the edge meets the band's top halfway down the drawing, at half its width, and
    // the right side lies at its whole width. On whole twips: the width is cut to 1,000 twips,
    // so the right side lies at 1,000 twips and the edge, which runs 1,000 twips across for
    // the 1,440 twips down, meets the band's top 720 twips down at 500 twips.
    let point = Length::UNITS_PER_POINT;
    let twip = Length::UNITS_PER_TWIP;
    assert_eq!(
        slanted_outline_ends(PolygonPlace::Exact),
        (
            100 * point + 500 * twip + 254,
            100 * point + 1_000 * twip + 508
        )
    );
    assert_eq!(
        slanted_outline_ends(PolygonPlace::TwipCorners),
        (100 * point + 500 * twip, 100 * point + 1_000 * twip)
    );
}

#[test]
fn cuts_a_polygon_corner_left_of_its_drawing_toward_zero_to_whole_twips() {
    // An upright left edge at -480 units of a drawing 1,000.4 twips wide: its share of the
    // width in whole twips is -22.22 twips, so on whole twips it lies 22 twips left of the
    // drawing, toward zero, not 23.
    let (_, quirks) = on_base_with(|p| p.with_variant(PolygonPlace::TwipCorners));
    let point = Length::UNITS_PER_POINT;
    let twip = Length::UNITS_PER_TWIP;
    let grid = super::decisions::polygon_grid(&quirks);
    let polygon = [
        (-480, 0),
        (21_600, 0),
        (21_600, 21_600),
        (16_200, 21_600),
        (-480, 21_600),
        (-480, 0),
    ];
    let size = (units(1_000 * twip + 508), units(72 * point));
    let outline = super::Outline::on_page(&polygon, (units(100 * point), Length::ZERO), size, grid);
    let (left, _) = outline
        .across((units(36 * point), units(48 * point)))
        .unwrap_or_default();
    assert_eq!(left.units(), 100 * point - 22 * twip);
}

#[test]
fn puts_a_rectangular_wrap_polygon_on_whole_twip_corners() {
    // A rectangular tight wrap on a drawing 2,161 twips (1,372,235 EMU) wide with a polygon
    // right edge at 21,590 of 21,600: exact scaling places the right edge at 2,160.0 twips
    // (1,440 + 2,160 = 3,600 twips = 180.00 pt, or 1,500 dots at 600 dpi, shifted by a -258 twip
    // offset to 2,582 twips = 1,075.83 dots -> 1,076 dots), while `PolygonPlace::TwipCorners`
    // truncates `21,590 * 2,161 / 21,600` to 2,159 whole twips (2,581 twips = 1,075.42 dots ->
    // 1,075 dots). A fractional-twip width (1,458,978 EMU = 2,297.60 twips) with right=21,684
    // likewise truncates `floor(2,297.60) * 21,684 / 21,600` to 2,305 whole twips.
    let start_x = |place: PolygonPlace, pos_x_emu: i64, cx_emu: i64, right_poly: i64| {
        let wrap = format!(
            r#"<wp:wrapTight wrapText="bothSides"><wp:wrapPolygon edited="0"><wp:start x="-300" y="0"/><wp:lineTo x="-300" y="21600"/><wp:lineTo x="{right_poly}" y="21600"/><wp:lineTo x="{right_poly}" y="0"/><wp:lineTo x="-300" y="0"/></wp:wrapPolygon></wp:wrapTight>"#
        );
        let shape = AnchoredShape {
            across: ("column", pos_x_emu),
            down: ("paragraph", 0),
            size: (cx_emu, 914_400),
            wrap: &wrap,
            outline: None,
            text: None,
        };
        let body = format!(
            "<w:p>{EXACT_18}<w:r>{}</w:r><w:r><w:t>x</w:t></w:r></w:p>",
            shape.drawing()
        );
        let target = on_base_with(|p| p.with_variant(place));
        let pass = pass_with(&body, (NORMAL, None), None, Numbering::default(), target);
        find(&pass.list, 'x').1
    };
    let twip = Length::UNITS_PER_TWIP;
    // Column left is 1,440 twips (72 pt) and `distR = 0` on `AnchoredShape`.
    // Case 1: `pos_x = -258` twips (`-163,830` EMU), `cx = 2,161` twips (`1,372,235` EMU),
    // `poly_right = 21,590`: `Exact` places the right edge at `1,440 - 258 + 2,160 = 3,342`
    // twips (1 twip right of `TwipCorners` at `3,341` twips).
    let narrow_exact = start_x(PolygonPlace::Exact, -163_830, 1_372_235, 21_590);
    let narrow_twip = start_x(PolygonPlace::TwipCorners, -163_830, 1_372_235, 21_590);
    assert_eq!(narrow_twip, 3_341 * twip);
    assert_eq!(narrow_exact - narrow_twip, twip);

    // Case 2: fractional-twip width `cx = 1,458,978` EMU (`2,297.60` twips, read as `2,297`
    // twips on `on_base_with`), `pos_x = -25` twips, `poly_right = 21,684`: `TwipCorners`
    // truncates `2,297 * 21,684 / 21,600` to `2,305` twips (`3,720` twips total), while `Exact`
    // keeps the fractional share (`+1,184` half-EMUs = `+0.93` twips).
    let wide_exact = start_x(PolygonPlace::Exact, -15_935, 1_458_978, 21_684);
    let wide_twip = start_x(PolygonPlace::TwipCorners, -15_935, 1_458_978, 21_684);
    assert_eq!(wide_twip, 3_720 * twip);
    assert!(wide_exact > wide_twip);
    assert!(wide_exact - wide_twip < twip);
}

/// A through wrap on the drawing's left side only, whose polygon's left edge runs from its top
/// left corner to two thirds of the way across its bottom.
const THROUGH_LEFT_SLANT: &str = r#"<wp:wrapThrough wrapText="left"><wp:wrapPolygon edited="1"><wp:start x="0" y="0"/><wp:lineTo x="21600" y="0"/><wp:lineTo x="21600" y="21600"/><wp:lineTo x="14400" y="21600"/><wp:lineTo x="0" y="0"/></wp:wrapPolygon></wp:wrapThrough>"#;

/// The place across in device dots of the first glyph of the paragraph "x", after two
/// paragraphs, beside a box 72 pt square, 150 pt from the page's left edge and 9 pt above the
/// paragraph, with
/// [`THROUGH_LEFT_SLANT`], under `outline`: the line's band meets the slanted edge from 9 to
/// 27 pt into the box, so the piece on its left is 84 pt wide and the one on its right 318 pt.
fn slanted_left_wrap_start(outline: PolygonWrap) -> i64 {
    let target = on_base_with(|p| p.with_variant(outline));
    let shape = AnchoredShape {
        across: ("page", 1_905_000),
        down: ("paragraph", -114_300),
        size: (914_400, 914_400),
        wrap: THROUGH_LEFT_SLANT,
        outline: None,
        text: None,
    };
    let body = format!(
        "{}{}<w:p>{EXACT_18}<w:r>{}</w:r><w:r><w:t>x</w:t></w:r></w:p>",
        p("w"),
        p("w"),
        shape.drawing()
    );
    let pass = pass_with(&body, (NORMAL, None), None, Numbering::default(), target);
    x_du(find(&pass.list, 'x').1)
}

#[test]
fn keeps_a_line_beside_a_polygon_outline_on_the_side_that_its_wrap_names() {
    // Beside the outline, the line stays on the drawing's left, as the wrap names, though the
    // piece on the right is wider; beside the bounds, which leave the left piece 78 pt wide,
    // it takes the widest piece, on the right of the box.
    let left = slanted_left_wrap_start(PolygonWrap::Outline);
    assert_eq!(left, x_du(Length::UNITS_PER_POINT * 72));
    let bounds = slanted_left_wrap_start(PolygonWrap::Bounds);
    assert_eq!(bounds, x_du(Length::UNITS_PER_POINT * 222));
}

#[test]
fn moves_a_line_beside_a_polygon_outline_and_past_a_bottom_that_a_step_reaches() {
    // Steps of 18 pt from the box's top reach its bottom at 72 pt. Where a step on the bottom
    // still meets the wrap, the line takes one step more. Beside the outline, the line's band
    // from 36 to 54 pt lies beside the free left of the polygon's bottom half, 36 pt higher;
    // beside a rectangle the outline changes nothing.
    let at_bottom = stepped_baseline(THROUGH_OPEN_BOTTOM, PolygonWrap::Bounds, StepEnd::AtBottom);
    let cases = [
        (
            THROUGH_OPEN_BOTTOM,
            PolygonWrap::Bounds,
            StepEnd::PastBottom,
            360,
        ),
        (
            THROUGH_OPEN_BOTTOM,
            PolygonWrap::Outline,
            StepEnd::AtBottom,
            -720,
        ),
        (
            THROUGH_OPEN_BOTTOM,
            PolygonWrap::Outline,
            StepEnd::PastBottom,
            -720,
        ),
        (THROUGH, PolygonWrap::Outline, StepEnd::AtBottom, 0),
        (THROUGH, PolygonWrap::Outline, StepEnd::PastBottom, 360),
    ];
    let moves: Vec<i64> = cases
        .iter()
        .map(|&(wrap, outline, end, _)| stepped_baseline(wrap, outline, end) - at_bottom)
        .collect();
    let expected: Vec<i64> = cases.iter().map(|case| du(case.3)).collect();
    assert_eq!(moves, expected);
}

#[test]
fn moves_a_line_of_multiple_spacing_in_steps_of_its_single_line() {
    // Double lines of the fake font at 10 pt are 20 pt high, twice its single line of 10 pt.
    // Past a box of 24 pt, steps of the single line end at 30 pt, 6 pt below the box, where
    // steps of the line's height would end at 40 pt.
    const DOUBLE: &str = r#"<w:pPr><w:spacing w:line="480" w:lineRule="auto"/></w:pPr>"#;
    let case = (THROUGH, DOUBLE, 304_800);
    let (below, next) = blocked_baselines(case, BlockedLines::BelowBox);
    assert_eq!(next - below, du(400));
    let (x, _) = blocked_baselines(case, BlockedLines::LineSteps);
    assert_eq!(x - below, du(120));
}

/// A chart of columns without series, whose frame alone decides whether it is drawn.
fn chart_without_series() -> Chart {
    Chart {
        id: String::new(),
        columns: Some(Box::new(Columns::plain(
            Vec::new(),
            0,
            crate::chart::ChartGroup::Columns {
                gap: 150,
                overlap: 0,
                stacking: crate::chart::BarStacking::Clustered,
            },
            Some(Title {
                lines: 0,
                size: 28,
                exact_size: None,
                font: crate::props::FontRef::MinorLatin,
                text: None,
                corner: None,
                overlay: false,
            }),
        ))),
        shapes: Vec::new(),
    }
}

#[test]
fn leaves_out_a_drawing_beyond_the_range_of_a_length_with_a_warning() {
    // No file gives such a box, since every length that a reader takes lies within
    // `Length::FILE_LIMIT`: the test places the boxes past the largest length itself.
    let (styles, settings) = (Styles::default(), Settings::default());
    let (theme, fonts) = (Theme::default(), FontTable::default());
    let context = base_context(&styles, &settings);
    let stories = context.for_stories();
    let sections = Sections::one(SectionLayout::plain(&Section::default(), 0));
    let mut layout = Layout::new(
        (&context, &stories),
        &sections,
        Shaper::new(&Fake, &theme, &fonts, &ShaperSettings::base()),
    );
    let far = Length::from_units(i64::MAX);
    let page = (units(1_000), units(1_000));
    let shape = Floating {
        part: Name::new("word/header1.xml"),
        width: units(10),
        height: units(10),
        ..Floating::default()
    };
    let chart = Floating {
        chart: Some(chart_without_series()),
        ..shape.clone()
    };
    // The whole box, and the frame of a chart's columns.
    layout.show_floating((&shape, Size::of(&shape)), (far, Length::ZERO), page);
    let items = layout.draw_sized((&chart, Size::of(&chart)), Length::ZERO, far);
    assert_eq!(items.len(), 0);
    let skipped = |drawing| Warning::DrawingSkipped {
        drawing,
        part: Name::new("word/header1.xml"),
        reason: Reason::OutOfRange,
    };
    let warnings: Vec<(&Warning, u32)> = layout.output.warnings.iter().collect();
    assert_eq!(
        warnings,
        [(&skipped(Drawing::Shape), 1), (&skipped(Drawing::Chart), 1)]
    );
    assert_eq!((layout.items.len(), layout.behind.len()), (0, 0));
}

#[test]
fn leaves_out_a_chart_that_its_layout_gives_no_place_with_a_warning() {
    // A chart without series has no value axis, so the layout of its columns gives no place;
    // the reader never gives one, and the test makes it itself.
    let (styles, settings) = (Styles::default(), Settings::default());
    let (theme, fonts) = (Theme::default(), FontTable::default());
    let context = base_context(&styles, &settings);
    let stories = context.for_stories();
    let sections = Sections::one(SectionLayout::plain(&Section::default(), 0));
    let mut layout = Layout::new(
        (&context, &stories),
        &sections,
        Shaper::new(&Fake, &theme, &fonts, &ShaperSettings::base()),
    );
    let chart = Floating {
        part: Name::new("word/document.xml"),
        width: units(100),
        height: units(100),
        chart: Some(chart_without_series()),
        ..Floating::default()
    };
    layout.draw_sized((&chart, Size::of(&chart)), Length::ZERO, Length::ZERO);
    let warnings: Vec<(&Warning, u32)> = layout.output.warnings.iter().collect();
    let skipped = Warning::DrawingSkipped {
        drawing: Drawing::Chart,
        part: Name::new("word/document.xml"),
        reason: Reason::NotPlaced,
    };
    assert_eq!(warnings, [(&skipped, 1)]);
}

#[test]
fn places_a_drawing_from_the_top_of_its_anchors_line_on_a_target_that_counts_from_it() {
    use crate::layout::testing::{on_base_with, pass_with};
    use crate::numbering::Numbering;
    use crate::quirks::FromLine;
    use f_office_paint::{Item, PathCommand};
    let shape = AnchoredShape {
        across: ("margin", 0),
        down: ("line", 0),
        size: (254_000, 127_000),
        wrap: "<wp:wrapNone/>",
        outline: Some(12_700),
        text: None,
    }
    .drawing();
    // Lines of exactly 12 pt. The first drawing is anchored at the paragraph's start, the
    // second after a line break, on the second line.
    let body = format!(
        r#"<w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact"/></w:pPr><w:r>{shape}<w:t>A</w:t><w:br/><w:t>B</w:t></w:r><w:r>{shape}</w:r><w:r><w:t>C</w:t></w:r></w:p>"#
    );
    let tops = |from: FromLine| -> Vec<Length> {
        let target = on_base_with(|p| p.with_variant(from));
        let list = pass_with(&body, ("", None), None, Numbering::default(), target).list;
        let mut tops: Vec<Length> = list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Path(path) => path
                    .commands
                    .iter()
                    .flat_map(PathCommand::points)
                    .map(|point| point.y)
                    .min(),
                _ => None,
            })
            .collect();
        tops.sort();
        tops
    };
    let [first, second] = tops(FromLine::ParagraphTop).try_into().unwrap();
    assert_eq!(first, second);
    let line = Length::from_twips(240).unwrap();
    assert_eq!(tops(FromLine::LineTop), [first, first + line]);
}

/// The x in whole device dots of the first glyph of the line "a" of a text box placed `twips`
/// right of the page's left edge, with a black outline `outline` EMU wide, on a target whose
/// box outlines take `rule`.
fn box_line_x(twips: i64, outline: i64, rule: BoxOutlineLeft) -> i64 {
    let shape = AnchoredShape {
        across: ("page", twips * 635),
        down: ("paragraph", 0),
        size: (2_540_000, 508_000),
        wrap: "<wp:wrapNone/>",
        outline: Some(outline),
        text: Some(ShapeText {
            blocks: "<w:p><w:r><w:t>a</w:t></w:r></w:p>",
            body: r#"<wps:bodyPr lIns="91440" tIns="45720" rIns="91440" bIns="45720"/>"#,
        }),
    };
    let body = format!("<w:p><w:r>{}</w:r></w:p>", shape.drawing());
    let target = on_base_with(|p| p.with_variant(rule));
    let list = pass_with(&body, ("", None), None, Numbering::default(), target).list;
    x_du(find(&list, 'a').1)
}

#[test]
fn cuts_half_a_text_box_outline_to_whole_twips_at_its_left_text_edge() {
    let shifts = |outline: i64| -> Vec<i64> {
        (2_000..2_012)
            .map(|twips| {
                box_line_x(twips, outline, BoxOutlineLeft::ExactHalf)
                    - box_line_x(twips, outline, BoxOutlineLeft::WholeTwipsHalf)
            })
            .collect()
    };
    // An outline of 15 twips keeps the text 7 twips in, not 7.5: some starts move a dot left.
    let start = shifts(9_525);
    assert!(
        start.iter().all(|shift| (0..=1).contains(shift)),
        "{start:?}"
    );
    assert!(start.contains(&1), "{start:?}");
    // An outline of 20 twips has a half of whole twips.
    assert!(shifts(12_700).iter().all(|&shift| shift == 0));
}

#[test]
fn cuts_half_a_text_box_outline_to_whole_twips_at_its_right_text_edge() {
    let right_x = |outline: i64, rule: BoxOutlineLeft| -> i64 {
        let shape = AnchoredShape {
            across: ("page", 1_530 * 635),
            down: ("paragraph", 0),
            size: (9_150 * 635, 508_000),
            wrap: "<wp:wrapNone/>",
            outline: Some(outline),
            text: Some(ShapeText {
                blocks: r#"<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
                body: r#"<wps:bodyPr lIns="91440" tIns="45720" rIns="91440" bIns="45720"/>"#,
            }),
        };
        let body = format!("<w:p><w:r>{}</w:r></w:p>", shape.drawing());
        let target = on_base_with(|p| p.with_variant(rule));
        let list = pass_with(&body, ("", None), None, Numbering::default(), target).list;
        find(&list, 'a').1
    };
    // Cutting half of a 15-twip outline from 7.5 to 7 twips on both horizontal edges widens the
    // column by a full twip while keeping the left text edge on the same dot at x = 1530 twips,
    // shifting a right-aligned line right by one twip; an even 20-twip outline moves nothing.
    assert_eq!(
        right_x(9_525, BoxOutlineLeft::WholeTwipsHalf) - right_x(9_525, BoxOutlineLeft::ExactHalf),
        Length::UNITS_PER_TWIP
    );
    assert_eq!(
        right_x(12_700, BoxOutlineLeft::WholeTwipsHalf)
            - right_x(12_700, BoxOutlineLeft::ExactHalf),
        0
    );
    // Fractional-twip outlines round half-outline to the nearest whole twip with exact half
    // twips rounding down: 4.5 twips (5715 EMU) -> 4 twips, 4.75/4.8 twips (6032/6096 EMU) -> 5
    // twips, 5.5 twips (6985 EMU) -> 5 twips, 5.75 twips (7302 EMU) -> 6 twips.
    let (_, quirks) = on_base_with(|p| p.with_variant(BoxOutlineLeft::WholeTwipsHalf));
    let twip = Length::UNITS_PER_TWIP;
    for (outline_emu, expected_twips) in [
        (5_080, 4),
        (5_715, 4),
        (6_032, 5),
        (6_096, 5),
        (6_985, 5),
        (7_302, 6),
        (9_525, 7),
    ] {
        let half = Length::from_units(outline_emu);
        assert_eq!(
            crate::layout::decisions::box_outline_left(&quirks, half),
            Length::from_units(expected_twips * twip),
            "outline_emu={outline_emu}"
        );
    }
}

#[test]
fn inline_drawing_keeps_exact_line_start_at_margin_and_text_cursor_after_text() {
    let inline_box = |prefix: &str, left_margin_twips: i64, ind_twips: i64| -> i64 {
        let body = format!(
            r#"<w:p><w:pPr><w:ind w:left="{ind_twips}"/></w:pPr>{prefix}<w:r><w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="1270000" cy="254000"/><wp:effectExtent l="9525" t="0" r="0" b="0"/><wp:docPr id="2" name="B"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="254000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:ln w="6096"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:ln></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>a</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"><a:noAutofit/></wps:bodyPr></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="{left_margin_twips}"/></w:sectPr>"#
        );
        let target = on_base_with(|p| p.with_variant(BoxOutlineLeft::WholeTwipsHalf));
        let list = pass_with(&body, ("", None), None, Numbering::default(), target).list;
        find(&list, 'a').1
    };
    // At line start, pgMar 740 (308.333 dots, grid_shift +0.333) + ind 133 + effectExtent 15 +
    // half-outline 5 = 893 twips = 372.083 dots -> dot 372 (1_133_856 half-EMUs).
    assert_eq!(inline_box("", 740, 133), 372 * 3_048);
    // After preceding text on pgMar 743 (309.583 dots, snapped to 310), the inline drawing
    // continues from the stepped text cursor rather than subtracting grid_shift (-0.417 dots).
    let after = inline_box(r#"<w:r><w:t xml:space="preserve">XX </w:t></w:r>"#, 743, 0);
    let at_start_743 = inline_box("", 743, 0);
    assert!(after > at_start_743);
}

/// The x and the baseline in whole device dots of the first glyph of the line "a" of a VML text box placed
/// `twips` right of the page's left edge, with an outline of `line` (such as `strokeweight =
/// "0.75pt"`), on a target whose VML box outlines take `rule`.
fn vml_box_line(twips: i64, line: &str, rule: VmlBoxOutline) -> (i64, i64) {
    let body = format!(
        r##"<w:p><w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml" type="#_x0000_t202" style="position:absolute;margin-left:{}.{:02}pt;margin-top:100pt;width:200pt;height:40pt;mso-position-horizontal-relative:page;mso-position-vertical-relative:page" {line}><v:textbox><w:txbxContent><w:p><w:r><w:t>a</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>"##,
        twips / 20,
        twips % 20 * 5
    );
    let target = on_base_with(|p| p.with_variant(rule));
    let list = pass_with(&body, ("", None), None, Numbering::default(), target).list;
    let (_, x, baseline) = find(&list, 'a');
    (x_du(x), baseline)
}

#[test]
fn keeps_the_text_of_a_vml_box_inside_its_outline_by_its_half_rounded_up_to_whole_twips() {
    let shifts = |line: &str| -> Vec<(i64, i64)> {
        (2_000..2_012)
            .map(|twips| {
                let (inside, middle) = (
                    vml_box_line(twips, line, VmlBoxOutline::InsideRoundedHalf),
                    vml_box_line(twips, line, VmlBoxOutline::Middle),
                );
                (inside.0 - middle.0, inside.1 - middle.1)
            })
            .collect()
    };
    // An outline of 15 twips keeps the text 8 twips in, 1.67 dots of 4.8 twips: the starts
    // move one dot or two, and the baseline two.
    let thin = shifts(r#"strokeweight="0.75pt""#);
    assert!(thin.iter().all(|&(x, _)| (1..=2).contains(&x)), "{thin:?}");
    assert!(thin.iter().any(|&(x, _)| x == 1), "{thin:?}");
    assert!(thin.iter().any(|&(x, _)| x == 2), "{thin:?}");
    assert!(thin.iter().all(|&(_, y)| y == 2), "{thin:?}");
    // A box without an outline keeps its text where it was.
    assert!(
        shifts(r#"stroked="f""#)
            .iter()
            .all(|&shift| shift == (0, 0))
    );
}

/// The start and baseline, in dots, of the line of a VML shape of 400 by 100 pt with the
/// default insets, of the shape type `shape_type` (with the `id` `t`), against those of a text
/// box of its size.
fn vml_type_shift(shape_type: &str, attributes: &str) -> (i64, i64) {
    let line = |kind: &str, attributes: &str| {
        let body = format!(
            r##"<w:p><w:r><w:pict><v:shapetype xmlns:v="urn:schemas-microsoft-com:vml" {shape_type}><v:shape xmlns:v="urn:schemas-microsoft-com:vml" type="#{kind}" {attributes} style="position:absolute;margin-left:100pt;margin-top:100pt;width:400pt;height:100pt;mso-position-horizontal-relative:page;mso-position-vertical-relative:page" stroked="f"><v:textbox><w:txbxContent><w:p><w:r><w:t>a</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>"##
        );
        let list = pass_with(&body, ("", None), None, Numbering::default(), on_base()).list;
        let (_, x, baseline) = find(&list, 'a');
        (x_du(x), baseline)
    };
    let (typed, plain) = (line("t", attributes), line("_x0000_t202", ""));
    (typed.0 - plain.0, typed.1 - plain.1)
}

#[test]
fn lays_the_text_of_a_vml_shape_in_its_types_text_rectangle_on_the_box_less_its_insets() {
    // A tenth of the 385.6 pt inside the insets across is 38.56 pt, 160.7 dots of 4.8 twips;
    // a twentieth of the 92.8 pt down is 4.64 pt, 19.3 dots.
    let (x, y) = vml_type_shift(
        r#"id="t" coordsize="21600,21600"><v:path textboxrect="2160,1080,19440,20520"/></v:shapetype"#,
        "",
    );
    assert!((160..=161).contains(&x), "{x}");
    assert!((19..=20).contains(&y), "{y}");
    // With a stretch point, the rectangle's 791 coordinates across scale as those down do:
    // 3.4 pt, 14.2 dots, each way. The shape's `adj` takes the place of the type's.
    let rounded = r#"id="t" coordsize="21600,21600" adj="5400"><v:formulas><v:f eqn="val #0"/><v:f eqn="prod @0 2929 10000"/><v:f eqn="sum width 0 @1"/><v:f eqn="sum height 0 @1"/></v:formulas><v:path limo="10800,10800" textboxrect="@1,@1,@2,@3"/></v:shapetype"#;
    let (x, y) = vml_type_shift(rounded, r#"adj="2700""#);
    assert!((14..=15).contains(&x), "{x}");
    assert!((14..=15).contains(&y), "{y}");
    // A formula that F-Office does not evaluate leaves the whole box.
    let unread = r#"id="t"><v:formulas><v:f eqn="sin #0 #1"/></v:formulas><v:path textboxrect="@0,0,21600,21600"/></v:shapetype"#;
    assert_eq!(vml_type_shift(unread, ""), (0, 0));
}

#[test]
fn places_a_header_drawing_from_the_body_area_on_a_target_that_asks() {
    use crate::layout::testing::{base, shape_top};
    use crate::quirks::StoryMarginArea;
    // A shape of the header at the top of the margins, above four lines with space after that
    // take the body down past the 1440 twip top margin: a target that keeps the section's
    // margins puts the shape at the top margin, one that takes the body's area at the body's
    // top. Without the four lines the header ends above the top margin and both agree.
    let shape = AnchoredShape {
        across: ("margin", 0),
        down: ("margin", 0),
        size: (914_400, 254_000),
        wrap: "<wp:wrapNone/>",
        outline: Some(12_700),
        text: None,
    };
    let lines = r#"<w:p><w:pPr><w:spacing w:after="400"/></w:pPr><w:r><w:t>h</w:t><w:br/><w:t>i</w:t><w:br/><w:t>j</w:t><w:br/><w:t>k</w:t></w:r></w:p>"#;
    let drawing = format!("<w:p><w:r>{}</w:r></w:p>", shape.drawing());
    let lay_out = |area: StoryMarginArea, header: &str| {
        let target = on_base_with(|p| p.with_variant(area));
        pass_with(
            &p("b"),
            (NORMAL, None),
            Some(header),
            Numbering::default(),
            target,
        )
        .list
    };
    // The header ends at 720 + 200 + 4 x 200 + 400 = 2120 twips, where the body starts.
    let tall = format!("{drawing}{lines}");
    let section = lay_out(StoryMarginArea::SectionMargins, &tall);
    assert_eq!(find(&section, 'b').2, base(2120));
    let at_margin = shape_top(&lay_out(StoryMarginArea::SectionMargins, &drawing));
    assert_eq!(
        shape_top(&lay_out(StoryMarginArea::BodyArea, &drawing)),
        at_margin
    );
    assert_eq!(shape_top(&section), at_margin);
    assert_eq!(
        shape_top(&lay_out(StoryMarginArea::BodyArea, &tall)),
        at_margin + (2120 - 1440) * Length::UNITS_PER_TWIP
    );
}

/// The top of a text box in units and the baseline in device dots of its line "a": the box
/// lies `down` (what the place down counts from, and the offset in whole twips) below
/// `before` paragraphs of the line "b" spaced 250/240 of a single line, with a black outline
/// `outline` EMU wide, on a target whose box text tops take `rule`.
fn box_top_and_line(
    down: (&str, i64),
    before: usize,
    outline: i64,
    rule: BoxTextTop,
) -> (i64, i64) {
    let shape = AnchoredShape {
        across: ("page", 2_000 * 635),
        down: (down.0, down.1 * 635),
        size: (2_540_000, 508_000),
        wrap: "<wp:wrapNone/>",
        outline: Some(outline),
        text: Some(ShapeText {
            blocks: "<w:p><w:r><w:t>a</w:t></w:r></w:p>",
            body: r#"<wps:bodyPr lIns="91440" tIns="45720" rIns="91440" bIns="45720"/>"#,
        }),
    };
    let spaced = r#"<w:p><w:pPr><w:spacing w:line="250" w:lineRule="auto"/></w:pPr><w:r><w:t>b</w:t></w:r></w:p>"#;
    let body = format!(
        "{}<w:p><w:r>{}</w:r></w:p>",
        spaced.repeat(before),
        shape.drawing()
    );
    let target = on_base_with(|p| p.with_variant(rule));
    let list = pass_with(&body, ("", None), None, Numbering::default(), target).list;
    (shape_top(&list), find(&list, 'a').2)
}

#[test]
fn starts_a_text_box_text_from_its_top_rounded_to_whole_twips() {
    use BoxTextTop::{ExactTop, NearestTwipTop};
    let twip = Length::UNITS_PER_TWIP;
    let mut moved = 0;
    for (before, offset) in (0..6).flat_map(|before| (100..112).map(move |offset| (before, offset)))
    {
        // The paragraphs above put the box's top at thirds of a twip. Its outline of 20 twips
        // has a half of whole twips, and the drawn outline starts that half above the box.
        let (top, rounded) =
            box_top_and_line(("paragraph", offset), before, 12_700, NearestTwipTop);
        let nearest = (top + 10 * twip + twip / 2).div_euclid(twip);
        // The text starts as in a box placed from the page at the nearest whole twip.
        let placed = box_top_and_line(("page", nearest), 0, 12_700, ExactTop).1;
        assert_eq!(rounded, placed, "{before} {offset}");
        let exact = box_top_and_line(("paragraph", offset), before, 12_700, ExactTop).1;
        moved += i64::from(rounded != exact);
    }
    assert!(moved > 0);
    // An outline of 15 twips keeps the text 7 twips below the box's top, as one of 14 twips
    // does, and some lines move a dot up.
    let mut cut = 0;
    for twips in 2_000..2_024 {
        let line = |outline, rule| box_top_and_line(("page", twips), 0, outline, rule).1;
        assert_eq!(
            line(9_525, NearestTwipTop),
            line(8_890, ExactTop),
            "{twips}"
        );
        cut += i64::from(line(9_525, NearestTwipTop) != line(9_525, ExactTop));
    }
    assert!(cut > 0);
}

#[test]
fn keeps_half_a_text_box_outline_above_its_text_rounded_to_the_nearest_twip() {
    use BoxTextTop::{ExactTop, NearestTwipTop};
    // An outline of 9.6 twips keeps the text 5 twips below the box's top, as one of 10 twips
    // does, and some lines lie a dot lower than with the half cut to 4 twips.
    let mut rounded_up = 0;
    for twips in 2_000..2_024 {
        let line = |outline, rule| box_top_and_line(("page", twips), 0, outline, rule).1;
        assert_eq!(
            line(6_096, NearestTwipTop),
            line(6_350, ExactTop),
            "{twips}"
        );
        rounded_up += i64::from(line(6_096, NearestTwipTop) != line(5_080, ExactTop));
    }
    assert!(rounded_up > 0);
}

/// The lines of the box of [`last_line`], of 12.5 pt unless one says another size.
#[derive(Clone, Copy, Debug)]
enum BoxLines {
    /// One line of single spacing without space before or after.
    Single,
    /// One line of single spacing without space before or after, of 10 pt: on the base target's
    /// dots of 0.24 pt a height of 41.67 dots, which rounds up, and an ascent and a descent
    /// that round to one dot less.
    SingleRoundsUp,
    /// One line of single spacing with space after.
    SpacedAfter,
    /// A line of 1.15 times single spacing above a line of single spacing.
    MultipleAbove,
    /// One line, whose single line is 250 twips, of at-least spacing with the given minimum in
    /// twips.
    AtLeast(i64),
}

/// Where a text box whose height runs `twips` past 400 twips puts the baseline of its last line,
/// the letter `a`, under `rule`, in dots.
fn last_line(twips: i64, lines: BoxLines, rule: BoxLastLine) -> i64 {
    let sized = |size: i64, line: i64, after: i64, letter: char| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="{after}" w:line="{line}" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:sz w:val="{size}"/></w:rPr><w:t>{letter}</w:t></w:r></w:p>"#
        )
    };
    let paragraph = |line: i64, after: i64, letter: char| sized(25, line, after, letter);
    let blocks = match lines {
        BoxLines::AtLeast(minimum) => {
            paragraph(minimum, 0, 'a').replace(r#"w:lineRule="auto""#, r#"w:lineRule="atLeast""#)
        }
        BoxLines::Single => paragraph(240, 0, 'a'),
        BoxLines::SingleRoundsUp => sized(20, 240, 0, 'a'),
        BoxLines::SpacedAfter => paragraph(240, 120, 'a'),
        BoxLines::MultipleAbove => paragraph(276, 0, 'b') + &paragraph(240, 0, 'a'),
    };
    let shape = AnchoredShape {
        across: ("page", 2_000 * 635),
        down: ("page", 2_000 * 635),
        size: (2_540_000, (400 + twips) * 635),
        wrap: "<wp:wrapNone/>",
        outline: None,
        text: Some(ShapeText {
            blocks: &blocks,
            body: r#"<wps:bodyPr lIns="91440" tIns="45720" rIns="91440" bIns="45720" anchor="t"><a:noAutofit/></wps:bodyPr>"#,
        }),
    };
    let body = format!("<w:p><w:r>{}</w:r></w:p>", shape.drawing());
    let target = on_base_with(|p| p.with_variant(rule));
    let list = pass_with(&body, ("", None), None, Numbering::default(), target).list;
    find(&list, 'a').2
}

/// How many dots the last line of a text box with `lines` moves under `BoxLastLine::RoomBelow`
/// against `BoxLastLine::Spaced`, for each height of 0 to 23 twips past 400 twips.
fn box_moves(lines: BoxLines) -> Vec<i64> {
    (0..24)
        .map(|twips| {
            last_line(twips, lines, BoxLastLine::RoomBelow)
                - last_line(twips, lines, BoxLastLine::Spaced)
        })
        .collect()
}

#[test]
fn moves_a_text_box_last_line_of_at_least_spacing_at_most_its_single_line_as_a_single_line() {
    // A line of at-least spacing whose minimum lies at or below its single line is a single
    // line, and moves as one; a line whose minimum lies above it keeps its place.
    let single = box_moves(BoxLines::Single);
    for minimum in [0, 200, 250] {
        assert_eq!(box_moves(BoxLines::AtLeast(minimum)), single, "{minimum}");
    }
    assert!(
        box_moves(BoxLines::AtLeast(300))
            .iter()
            .all(|&dots| dots == 0)
    );
}

#[test]
fn moves_a_text_box_last_line_down_by_the_room_below_it() {
    use BoxLastLine::{RoomBelow, Spaced};
    // Each twip of height moves the room below the line by a part of a dot: the line sits one
    // dot lower in some boxes and keeps its place in the others.
    let moves = box_moves(BoxLines::Single);
    let lower = moves.iter().filter(|&&dots| dots == 1).count();
    assert!((1..24).contains(&lower), "{moves:?}");
    assert!(
        moves.iter().all(|&dots| dots == 0 || dots == 1),
        "{moves:?}"
    );
    // A line whose height rounds up, which its spacing puts from its rounded exact bottom, sits
    // from its rounded top too: one dot off its spacing's place where its top's part of a dot
    // and the room below it put it there, and at its spacing's place in the others.
    let moves: Vec<i64> = (0..24)
        .map(|twips| {
            last_line(twips, BoxLines::SingleRoundsUp, RoomBelow)
                - last_line(twips, BoxLines::SingleRoundsUp, Spaced)
        })
        .collect();
    let off_spacing = moves.iter().filter(|&&dots| dots != 0).count();
    assert!((1..24).contains(&off_spacing), "{moves:?}");
    assert!(moves.iter().all(|&dots| dots.abs() <= 1), "{moves:?}");
    // A line with space after, and a line below a line of other spacing, keep the place of
    // their spacing.
    for lines in [BoxLines::SpacedAfter, BoxLines::MultipleAbove] {
        for twips in 0..24 {
            assert_eq!(
                last_line(twips, lines, RoomBelow),
                last_line(twips, lines, Spaced),
                "{lines:?} {twips}"
            );
        }
    }
}

/// A through wrap whose outline's top slants from 15 pt down the box at its left to 12 pt at its
/// right, on a box 72 pt high.
const THROUGH_SLANTED_TOP: &str = r#"<wp:wrapThrough wrapText="bothSides"><wp:wrapPolygon edited="1"><wp:start x="0" y="4500"/><wp:lineTo x="0" y="21600"/><wp:lineTo x="21600" y="21600"/><wp:lineTo x="21600" y="3600"/><wp:lineTo x="0" y="4500"/></wp:wrapPolygon></wp:wrapThrough>"#;

/// The baseline in device dots of the line "x", in the fake font at 10 pt with the paragraph
/// properties `spacing`, that anchors a box as wide as the page and 1 inch high with the wrap
/// `wrap` at the paragraph's top, under `band`, where a line meets a polygon's outline.
fn wrap_band_baseline(wrap: &str, spacing: &str, band: LineWrapBand) -> i64 {
    let target = on_base_with(|p| p.with_variant(PolygonWrap::Outline).with_variant(band));
    let shape = AnchoredShape {
        across: ("page", 0),
        down: ("paragraph", 0),
        size: (7_772_400, 914_400),
        wrap,
        outline: None,
        text: None,
    };
    let body = format!(
        "<w:p>{spacing}<w:r>{}</w:r><w:r><w:t>x</w:t></w:r></w:p>",
        shape.drawing()
    );
    let pass = pass_with(&body, (NORMAL, None), None, Numbering::default(), target);
    find(&pass.list, 'x').2
}

#[test]
fn a_line_of_multiple_spacing_meets_wraps_over_its_single_line() {
    // A line of double spacing is 20 pt high over a single line of 10 pt. Both a slanted
    // polygon outline and a square wrap whose top lies in the 10 pt extra (12 to 15 pt down)
    // push the line below the box under WholeLine and leave it on the first line under
    // SingleLine. An exact line of 20 pt meets the wrap under both.
    const DOUBLE: &str = r#"<w:pPr><w:spacing w:line="480" w:lineRule="auto"/></w:pPr>"#;
    const EXACT_20: &str = r#"<w:pPr><w:spacing w:line="400" w:lineRule="exact"/></w:pPr>"#;
    let moves = |wrap, spacing| {
        wrap_band_baseline(wrap, spacing, LineWrapBand::WholeLine)
            - wrap_band_baseline(wrap, spacing, LineWrapBand::SingleLine)
    };
    assert_eq!(
        [
            moves(THROUGH_SLANTED_TOP, DOUBLE),
            moves(THROUGH_SLANTED_TOP, EXACT_20),
        ],
        [du(1440), 0]
    );

    let square_in_extra = |spacing: &str, band: LineWrapBand| {
        let target = on_base_with(|p| p.with_variant(band));
        let shape = AnchoredShape {
            across: ("page", 0),
            down: ("paragraph", 15 * 12_700),
            size: (7_772_400, 914_400),
            wrap: r#"<wp:wrapSquare wrapText="bothSides"/>"#,
            outline: None,
            text: None,
        };
        let body = format!(
            "<w:p>{spacing}<w:r>{}</w:r><w:r><w:t>x</w:t></w:r></w:p>",
            shape.drawing()
        );
        let pass = pass_with(&body, (NORMAL, None), None, Numbering::default(), target);
        find(&pass.list, 'x').2
    };
    assert!(
        square_in_extra(DOUBLE, LineWrapBand::WholeLine)
            > square_in_extra(DOUBLE, LineWrapBand::SingleLine)
    );
    assert_eq!(
        square_in_extra(EXACT_20, LineWrapBand::WholeLine),
        square_in_extra(EXACT_20, LineWrapBand::SingleLine)
    );
}

#[test]
fn top_and_bottom_wrap_band_in_extra_leaves_line_above_in_mode_15_only() {
    const DOUBLE: &str = r#"<w:pPr><w:spacing w:line="480" w:lineRule="auto"/></w:pPr>"#;
    const EXACT_20: &str = r#"<w:pPr><w:spacing w:line="400" w:lineRule="exact"/></w:pPr>"#;
    let y_of = |spacing: &str, mode: u32, band: LineWrapBand| {
        let target = on_base_with(|p| p.with_variant(band));
        let shape = AnchoredShape {
            across: ("column", 0),
            down: ("paragraph", 15 * 12_700),
            size: (100 * 12_700, 100 * 12_700),
            wrap: "<wp:wrapTopAndBottom/>",
            outline: None,
            text: None,
        };
        let body = format!(
            "<w:p>{spacing}<w:r>{}</w:r><w:r><w:t>x</w:t></w:r></w:p>",
            shape.drawing()
        );
        let pass = pass_with(
            &body,
            (NORMAL, Some(mode)),
            None,
            Numbering::default(),
            target,
        );
        find(&pass.list, 'x').2
    };
    let m15_single = y_of(DOUBLE, 15, LineWrapBand::SingleLine);
    let m15_whole = y_of(DOUBLE, 15, LineWrapBand::WholeLine);
    let m14_single = y_of(DOUBLE, 14, LineWrapBand::SingleLine);
    assert!(m15_whole > m15_single);
    assert_eq!(m14_single, m15_whole);
    assert_eq!(
        y_of(EXACT_20, 15, LineWrapBand::SingleLine),
        y_of(EXACT_20, 15, LineWrapBand::WholeLine)
    );
}

#[test]
fn clamps_wrapped_body_drawings_to_page_width_and_mode_15_body_bottom() {
    let pt = |n: i64| n * 12_700;
    let place_box = |mode: Option<u32>, across: (&str, i64), down: (&str, i64), w: i64, wrap| {
        let shape = AnchoredShape {
            across: (across.0, pt(across.1)),
            down: (down.0, pt(down.1)),
            size: (pt(w), pt(60)),
            wrap,
            outline: None,
            text: Some(ShapeText {
                blocks: "<w:p><w:r><w:t>B</w:t></w:r></w:p>",
                body: r#"<wps:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/>"#,
            }),
        };
        let body = format!(
            "<w:p><w:r>{}</w:r><w:r><w:t>x</w:t></w:r></w:p>",
            shape.drawing()
        );
        let pass = pass_with(&body, (NORMAL, mode), None, Numbering::default(), on_base());
        let (_, x, y) = find(&pass.list, 'B');
        (x, y)
    };
    let square = r#"<wp:wrapSquare wrapText="bothSides"/>"#;
    let none = "<wp:wrapNone/>";
    // Default page is Letter (612x792 pt) with 72 pt margins (body y = 72..720).
    // Mode 15 wrapped paragraph-relative box overflowing bottom (72 + 650 + 60 = 782 > 720)
    // clamps up by 62 pt compared to mode 14 and wrapNone.
    let (x15, y15) = place_box(Some(15), ("column", 0), ("paragraph", 650), 200, square);
    let (_, y14) = place_box(Some(14), ("column", 0), ("paragraph", 650), 200, square);
    let (_, y_none) = place_box(Some(15), ("column", 0), ("paragraph", 650), 200, none);
    assert_eq!(y14, y_none);
    assert!((y14 - y15 - du(62 * 20)).abs() <= 2, "y14={y14} y15={y15}");
    // Wrapped box wider than the page (700 > 612) clamps to x = 0 (72 pt left of column).
    let (x_wide, _) = place_box(Some(15), ("column", 0), ("paragraph", 20), 700, square);
    let (x_wide_none, _) = place_box(Some(15), ("column", 0), ("paragraph", 20), 700, none);
    assert_eq!(x_wide_none, x15);
    assert_eq!(x_wide, 0);
    assert_eq!(x15, Length::from_points(72).unwrap().units());
}

#[test]
fn moves_a_later_line_with_an_oversized_word_below_a_wrap() {
    // A floating square wrap starts at 72 pt from the column edge and is 48 pt tall. Line 1
    // ("a") fits in the 72 pt narrowed piece; line 2 starts with a 20-character word (100 pt >
    // 72 pt) that must move below the wrap rather than splitting beside it.
    let shape = AnchoredShape {
        across: ("column", 72 * 12_700),
        down: ("paragraph", 0),
        size: (396 * 12_700, 48 * 12_700),
        wrap: r#"<wp:wrapSquare wrapText="bothSides"/>"#,
        outline: None,
        text: None,
    };
    let long_word = "w".repeat(20);
    let body = format!(
        "<w:p><w:r>{}</w:r><w:r><w:t>a {long_word}</w:t></w:r></w:p>",
        shape.drawing()
    );
    let pass = pass_with(
        &body,
        (NORMAL, Some(15)),
        None,
        Numbering::default(),
        on_base(),
    );
    let (_, _, a_y) = find(&pass.list, 'a');
    let (_, _, w_y) = find(&pass.list, 'w');
    // Line 2 moves below the 48 pt box instead of sitting one 10 pt line below line 1.
    assert!(w_y - a_y >= du(48 * 20), "a_y={a_y} w_y={w_y}");
}

#[test]
fn wraps_earlier_paragraphs_around_an_upward_reaching_paragraph_anchor() {
    // A full-width 60 pt box anchored to paragraph 2 with a -8 pt paragraph-relative vertical
    // offset reaches upward into paragraph 1 ("a"), pushing paragraph 1 below the box while
    // keeping the box pinned at its first-pass position.
    let wide = AnchoredShape {
        across: ("column", 0),
        down: ("paragraph", -8 * 12_700),
        size: (5_943_600, 60 * 12_700),
        wrap: SQUARE_WRAP,
        outline: None,
        text: None,
    };
    let body = format!(
        "<w:p><w:r><w:t>a</w:t></w:r></w:p><w:p><w:r>{}</w:r><w:r><w:t>b</w:t></w:r></w:p>",
        wide.drawing()
    );
    let pass = passes(&body);
    let top_y = crate::layout::testing::base(1440);
    let (_, _, a_y) = find(&pass.list, 'a');
    let (_, _, b_y) = find(&pass.list, 'b');
    assert!(a_y > top_y + du(50 * 20), "a_y={a_y}");
    assert!(b_y > a_y, "a_y={a_y} b_y={b_y}");
    // A narrow left 150 pt box with the same negative offset wraps paragraph 1 beside it on the
    // right rather than pushing it below.
    let narrow = AnchoredShape {
        across: ("column", 0),
        down: ("paragraph", -8 * 12_700),
        size: (150 * 12_700, 60 * 12_700),
        wrap: SQUARE_WRAP,
        outline: None,
        text: None,
    };
    let side_body = format!(
        "<w:p><w:r><w:t>a</w:t></w:r></w:p><w:p><w:r>{}</w:r><w:r><w:t>b</w:t></w:r></w:p>",
        narrow.drawing()
    );
    let side = passes(&side_body);
    let (_, a_x, a_y_side) = find(&side.list, 'a');
    assert!(a_x > Length::from_points(200).unwrap().units(), "a_x={a_x}");
    assert_eq!(a_y_side, top_y);
    // The same upward wrap rule holds inside a table cell (handled in one cell pass+rewind).
    let cell_body = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="7200" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="7200"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="7200" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>a</w:t></w:r></w:p><w:p><w:r>{}</w:r><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
        wide.drawing()
    );
    let cell = passes(&cell_body);
    let (_, _, first_y) = find(&cell.list, 'a');
    let (_, _, second_y) = find(&cell.list, 'b');
    assert!(first_y > top_y + du(50 * 20), "first_y={first_y}");
    assert!(second_y > first_y, "first_y={first_y} second_y={second_y}");
}

#[test]
fn wraps_earlier_header_paragraphs_around_upward_and_page_anchors_in_mode_15() {
    use crate::layout::testing::{NORMAL, lay_out_with_header};
    let narrow = AnchoredShape {
        across: ("column", 0),
        down: ("paragraph", -18 * 12_700),
        size: (48 * 12_700, 45 * 12_700),
        wrap: SQUARE_WRAP,
        outline: None,
        text: None,
    };
    let header = format!(
        "<w:p><w:r><w:t>a</w:t></w:r></w:p><w:p><w:r>{}</w:r><w:r><w:t>b</w:t></w:r></w:p>",
        narrow.drawing()
    );
    let body = "<w:p><w:r><w:t>z</w:t></w:r></w:p>";
    let m15 = lay_out_with_header(body, NORMAL, Some(15), Some(&header));
    let m14 = lay_out_with_header(body, NORMAL, Some(14), Some(&header));
    let margin = Length::from_points(72).unwrap().units();
    // Mode 15 wraps the earlier header paragraph beside the 48 pt box; mode 14 leaves it at the
    // margin.
    assert!(find(&m15, 'a').1 > margin + Length::from_points(40).unwrap().units());
    assert!(find(&m14, 'a').1 < margin + Length::from_points(5).unwrap().units());
    // A page-relative wrap anchored on paragraph 2 of a mode-15 header also wraps paragraph 1.
    let page_box = AnchoredShape {
        across: ("page", 72 * 12_700),
        down: ("page", 36 * 12_700),
        size: (48 * 12_700, 45 * 12_700),
        wrap: SQUARE_WRAP,
        outline: None,
        text: None,
    };
    let page_hdr = format!(
        "<w:p><w:r><w:t>a</w:t></w:r></w:p><w:p><w:r>{}</w:r><w:r><w:t>b</w:t></w:r></w:p>",
        page_box.drawing()
    );
    let m15_page = lay_out_with_header(body, NORMAL, Some(15), Some(&page_hdr));
    assert!(find(&m15_page, 'a').1 > margin + Length::from_points(40).unwrap().units());
    // A tall upward wrapTopAndBottom in a mode-15 header pushes paragraph 1 below the box and
    // expands the header so the body moves down too.
    let tb = AnchoredShape {
        across: ("column", 0),
        down: ("paragraph", -18 * 12_700),
        size: (48 * 12_700, 54 * 12_700),
        wrap: "<wp:wrapTopAndBottom/>",
        outline: None,
        text: None,
    };
    let tb_hdr = format!(
        "<w:p><w:r><w:t>a</w:t></w:r></w:p><w:p><w:r>{}</w:r><w:r><w:t>b</w:t></w:r></w:p>",
        tb.drawing()
    );
    let m15_tb = lay_out_with_header(body, NORMAL, Some(15), Some(&tb_hdr));
    assert!(find(&m15_tb, 'z').2 > find(&m15, 'z').2);
}

#[test]
fn empty_header_lines_wrap_in_mode_15_and_stay_before_mode_15() {
    use crate::layout::testing::{NORMAL, lay_out_with_header};
    let body = "<w:p><w:r><w:t>z</w:t></w:r></w:p>";
    // Default test section has top margin 72 pt and header distance 36 pt; place a 40 pt box at
    // page y = 40 pt..80 pt so an empty header line wrapping below it pushes the body past 80 pt,
    // while empty header lines that stay over it end before 72 pt and leave the body at 72 pt.
    let box_shape = AnchoredShape {
        across: ("margin", 0),
        down: ("page", 40 * 12_700),
        size: (468 * 12_700, 40 * 12_700),
        wrap: "<wp:wrapTopAndBottom/>",
        outline: None,
        text: None,
    };
    let three_empty = format!("<w:p><w:r>{}</w:r></w:p><w:p/><w:p/>", box_shape.drawing());
    let one_empty = format!("<w:p><w:r>{}</w:r></w:p>", box_shape.drawing());

    let m15_three = find(
        &lay_out_with_header(body, NORMAL, Some(15), Some(&three_empty)),
        'z',
    )
    .2;
    let m14_three = find(
        &lay_out_with_header(body, NORMAL, Some(14), Some(&three_empty)),
        'z',
    )
    .2;
    let m15_one = find(
        &lay_out_with_header(body, NORMAL, Some(15), Some(&one_empty)),
        'z',
    )
    .2;
    let m14_one = find(
        &lay_out_with_header(body, NORMAL, Some(14), Some(&one_empty)),
        'z',
    )
    .2;

    // Mode 15 wraps empty header lines around drawings in both multi-block and single-block headers.
    assert!(m15_three > m14_three, "{m15_three} vs {m14_three}");
    assert!(m15_one > m14_one, "{m15_one} vs {m14_one}");
    // Mode 14 keeps empty header lines over drawings in both multi-block and single-block headers.
    assert_eq!(m14_three, m14_one);
}

#[test]
fn empty_lines_in_header_table_cells_wrap_before_mode_15() {
    use crate::layout::testing::{NORMAL, lay_out_with_header};
    let body = "<w:p><w:r><w:t>z</w:t></w:r></w:p>";
    let box_shape = AnchoredShape {
        across: ("column", 0),
        down: ("paragraph", 10 * 12_700),
        size: (88 * 12_700, 55 * 12_700),
        wrap: r#"<wp:wrapSquare wrapText="bothSides"/>"#,
        outline: None,
        text: None,
    };
    let cell_header = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="9360" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="7360"/></w:tblGrid><w:tr><w:trPr><w:trHeight w:val="1200"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r>{}</w:r></w:p></w:tc><w:tc><w:tcPr><w:tcW w:w="7360" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>c</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#,
        box_shape.drawing()
    );
    let m15 = find(
        &lay_out_with_header(body, NORMAL, Some(15), Some(&cell_header)),
        'z',
    )
    .2;
    let m14 = find(
        &lay_out_with_header(body, NORMAL, Some(14), Some(&cell_header)),
        'z',
    )
    .2;
    let m12 = find(
        &lay_out_with_header(body, NORMAL, Some(12), Some(&cell_header)),
        'z',
    )
    .2;
    // Empty paragraphs inside a header table cell wrap below the in-cell drawing in every mode.
    assert_eq!(m14, m15);
    assert_eq!(m12, m15);
}

#[test]
fn clears_stacked_square_and_band_wraps_iteratively() {
    let pt = 12_700;
    let shape = |y_pt: i64, w_pt: i64, h_pt: i64, wrap: &'static str| AnchoredShape {
        across: ("column", 0),
        down: ("paragraph", y_pt * pt),
        size: (w_pt * pt, h_pt * pt),
        wrap,
        outline: None,
        text: None,
    };
    let head = "<w:p><w:r><w:t>H</w:t></w:r></w:p>";
    // Two stacked full-width wrapSquare boxes push an intervening empty paragraph below both,
    // placing "N" one line below the second box (157 pt below the anchor paragraph).
    let stacked_sq = format!(
        "{head}<w:p><w:r>{}</w:r><w:r>{}</w:r></w:p><w:p/><w:p><w:r><w:t>N</w:t></w:r></w:p>",
        shape(15, 460, 100, SQUARE_WRAP).drawing(),
        shape(117, 460, 40, SQUARE_WRAP).drawing(),
    );
    let sq_list = passes(&stacked_sq);
    let (_, _, h_y) = find(&sq_list.list, 'H');
    let (_, _, n_sq_y) = find(&sq_list.list, 'N');
    // 1 line of H + 157 pt (both boxes) + 1 empty line > 165 pt below H.
    assert!(n_sq_y > h_y + du(165 * 20), "h_y={h_y} n_sq_y={n_sq_y}");
    // Full-width wrapTopAndBottom above full-width wrapSquare produces the same vertical place.
    let tb_then_sq = format!(
        "{head}<w:p><w:r>{}</w:r><w:r>{}</w:r></w:p><w:p/><w:p><w:r><w:t>N</w:t></w:r></w:p>",
        shape(15, 460, 100, "<wp:wrapTopAndBottom/>").drawing(),
        shape(117, 460, 40, SQUARE_WRAP).drawing(),
    );
    let tb_list = passes(&tb_then_sq);
    assert_eq!(find(&tb_list.list, 'N').2, n_sq_y);
    // Full-width wrapSquare above narrow left wrapSquare wraps "N" beside the narrow second box.
    let sq_then_narrow = format!(
        "{head}<w:p><w:r>{}</w:r><w:r>{}</w:r></w:p><w:p><w:r><w:t>N</w:t></w:r></w:p>",
        shape(15, 460, 100, SQUARE_WRAP).drawing(),
        shape(117, 180, 80, SQUARE_WRAP).drawing(),
    );
    let narrow_list = passes(&sq_then_narrow);
    let (_, n_x, _) = find(&narrow_list.list, 'N');
    let margin = Length::from_points(72).unwrap().units();
    assert!(n_x > margin + Length::from_points(170).unwrap().units());
    // Space before on "N" is preserved below the final cleared wrap of a stacked chain.
    let with_before = format!(
        "{head}<w:p><w:r>{}</w:r><w:r>{}</w:r></w:p><w:p><w:pPr><w:spacing w:before=\"240\"/></w:pPr><w:r><w:t>N</w:t></w:r></w:p>",
        shape(15, 460, 100, SQUARE_WRAP).drawing(),
        shape(117, 460, 40, SQUARE_WRAP).drawing(),
    );
    let no_before = format!(
        "{head}<w:p><w:r>{}</w:r><w:r>{}</w:r></w:p><w:p><w:r><w:t>N</w:t></w:r></w:p>",
        shape(15, 460, 100, SQUARE_WRAP).drawing(),
        shape(117, 460, 40, SQUARE_WRAP).drawing(),
    );
    let y_with = find(&passes(&with_before).list, 'N').2;
    let y_without = find(&passes(&no_before).list, 'N').2;
    assert_eq!(y_with - y_without, du(240));
}

#[test]
fn pins_pass_one_paragraph_wraps_on_early_wrap_reflow_in_compat_below_15() {
    use crate::layout::testing::passes_mode;
    const EMU_PER_PT: i64 = 12_700;
    let p1 = (1..=54)
        .map(|i| format!("word{i:02}"))
        .collect::<Vec<_>>()
        .join(" ");
    let anchor_b = AnchoredShape {
        across: ("column", 200 * EMU_PER_PT),
        down: ("paragraph", 6_985),
        size: (20 * EMU_PER_PT, 20 * EMU_PER_PT),
        wrap: "<wp:wrapTopAndBottom/>",
        outline: None,
        text: None,
    }
    .drawing();
    let anchor_c = AnchoredShape {
        across: ("margin", 348 * EMU_PER_PT),
        down: ("margin", 0),
        size: (120 * EMU_PER_PT, 60 * EMU_PER_PT),
        wrap: SQUARE_WRAP,
        outline: None,
        text: None,
    }
    .drawing();
    let same_para = format!(
        "<w:p><w:r><w:t>{p1}</w:t></w:r></w:p><w:p><w:r><w:t>M</w:t></w:r></w:p><w:p><w:r>{anchor_b}</w:r><w:r>{anchor_c}</w:r><w:r><w:t>Z</w:t></w:r></w:p>"
    );
    let m14 = passes_mode(&same_para, Some(14));
    let m15 = passes_mode(&same_para, Some(15));
    // In mode 14, anchor B stays pinned at pass-1 y and pushes "M" down by ~20 pt; in mode 15,
    // anchor B moves down with paragraph 3 so "M" stays above it.
    let m14_y = find(&m14.list, 'M').2;
    let m15_y = find(&m15.list, 'M').2;
    assert!(m14_y > m15_y + du(15 * 20), "m14_y={m14_y} m15_y={m15_y}");

    // When anchor C is anchored in an earlier paragraph (p1) before anchor B (p3), anchor B is
    // not pinned even in mode 14.
    let earlier_c = format!(
        "<w:p><w:r>{anchor_c}</w:r><w:r><w:t>{p1}</w:t></w:r></w:p><w:p><w:r><w:t>M</w:t></w:r></w:p><w:p><w:r>{anchor_b}</w:r><w:r><w:t>Z</w:t></w:r></w:p>"
    );
    let m14_earlier = passes_mode(&earlier_c, Some(14));
    assert_eq!(find(&m14_earlier.list, 'M').2, m15_y);
}

#[test]
fn clamps_mode_15_wrapped_body_drawings_to_effective_body_top_below_tall_header() {
    let pt = |n: i64| n * 12_700;
    // Four 15 pt exact lines starting at header distance 36 pt end at 96 pt > 72 pt top margin.
    let tall_header = (0..4)
        .map(|_| r#"<w:p><w:pPr><w:spacing w:line="300" w:lineRule="exact"/></w:pPr><w:r><w:t>H</w:t></w:r></w:p>"#)
        .collect::<String>();
    let box_y = |mode: u32, down: (&str, i64), wrap: &str| {
        let shape = AnchoredShape {
            across: ("column", pt(300)),
            down: (down.0, pt(down.1)),
            size: (pt(72), pt(60)),
            wrap,
            outline: None,
            text: Some(ShapeText {
                blocks: "<w:p><w:r><w:t>B</w:t></w:r></w:p>",
                body: r#"<wps:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/>"#,
            }),
        };
        let body = format!(
            "<w:p><w:r>{}</w:r><w:r><w:t>x</w:t></w:r></w:p>",
            shape.drawing()
        );
        let list = lay_out_with_header(&body, NORMAL, Some(mode), Some(&tall_header));
        find(&list, 'B').2
    };
    let square = SQUARE_WRAP;
    let none = "<wp:wrapNone/>";
    let y_m15_sq = box_y(15, ("paragraph", -21), square);
    let y_m15_none = box_y(15, ("paragraph", -21), none);
    let y_m14_sq = box_y(14, ("paragraph", -21), square);
    let y_m15_page = box_y(15, ("page", 50), square);
    // Mode 15 paragraph-relative wrapSquare clamps up to effective body_top (96 pt), 21 pt below
    // its unclamped position (75 pt), whereas wrapNone, mode 14, and relativeFrom="page" do not.
    assert!((y_m15_sq - y_m15_none - du(21 * 20)).abs() <= 2);
    assert_eq!(y_m14_sq, y_m15_none);
    assert!(y_m15_page < y_m15_none);
}

#[test]
fn clamps_mode_14_wrapped_body_drawings_to_physical_page_edges() {
    let pt = |n: i64| n * 12_700;
    let place = |mode: u32, down: (&str, i64), wrap: &str, lead: usize| {
        let shape = AnchoredShape {
            across: ("column", pt(200)),
            down: (down.0, pt(down.1)),
            size: (pt(100), pt(100)),
            wrap,
            outline: None,
            text: Some(ShapeText {
                blocks: "<w:p><w:r><w:t>B</w:t></w:r></w:p>",
                body: r#"<wps:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/>"#,
            }),
        };
        let mut body = String::new();
        for _ in 0..lead {
            body.push_str(
                r#"<w:p><w:pPr><w:spacing w:line="480" w:lineRule="exact"/></w:pPr><w:r><w:t>L</w:t></w:r></w:p>"#,
            );
        }
        let _ = std::fmt::Write::write_fmt(
            &mut body,
            format_args!(
                "<w:p><w:r>{}</w:r><w:r><w:t>A</w:t></w:r></w:p>",
                shape.drawing()
            ),
        );
        let pass = crate::layout::testing::passes_mode(&body, Some(mode));
        let (box_page, _, y_box) = find(&pass.list, 'B');
        let (anchor_page, _, _) = find(&pass.list, 'A');
        (anchor_page, box_page, y_box)
    };
    let square = SQUARE_WRAP;
    let none = "<wp:wrapNone/>";
    let top_bot = "<wp:wrapTopAndBottom/>";
    // Mode 14 wrapped paragraph-relative box overflowing 792 pt clamps to 692 pt;
    // wrapNone and mode 15 page-relative stay unclamped.
    let (sq_anchor_page, sq_box_page, y_sq) = place(14, ("paragraph", 20), square, 26);
    let (_, _, y_none) = place(14, ("paragraph", 20), none, 26);
    let (_, _, y_m15_page) = place(15, ("page", 750), square, 0);
    assert_eq!((sq_anchor_page, sq_box_page), (0, 0));
    assert!(
        (y_none - y_sq - du(24 * 20)).abs() <= 2,
        "y_sq={y_sq} y_none={y_none}"
    );
    assert!((y_m15_page - y_sq - du(58 * 20)).abs() <= 2);
    // Mode 14 negative y clamps to page top (0 pt), while positive y in top margin stays unclamped.
    let (_, _, y_neg) = place(14, ("paragraph", -100), square, 0);
    let (_, _, y_neg_none) = place(14, ("paragraph", -100), none, 0);
    let (_, _, y_in_margin) = place(14, ("paragraph", -30), square, 0);
    assert!((y_neg - y_neg_none - du(28 * 20)).abs() <= 2);
    assert!((y_in_margin - y_neg - du(42 * 20)).abs() <= 2);
    // Mode 14 wrapTopAndBottom clamped above its own anchor pushes both anchor and drawing to page 2.
    let (tb_anchor_page, tb_box_page, _) = place(14, ("paragraph", 20), top_bot, 26);
    assert_eq!((tb_anchor_page, tb_box_page), (1, 1));
}

#[test]
fn shifts_legacy_column_anchor_beside_earlier_left_wrap() {
    let pt = |n: i64| n * 12_700;
    let exact =
        r#"<w:pPr><w:spacing w:before="0" w:after="0" w:line="280" w:lineRule="exact"/></w:pPr>"#;
    let make_box = |label: &'static str,
                    across: (&'static str, i64),
                    down_pt: i64,
                    size: (i64, i64),
                    wrap: &'static str| {
        AnchoredShape {
            across: (across.0, pt(across.1)),
            down: ("paragraph", pt(down_pt)),
            size: (pt(size.0), pt(size.1)),
            wrap,
            outline: None,
            text: Some(ShapeText {
                blocks: if label == "O" {
                    "<w:p><w:r><w:t>O</w:t></w:r></w:p>"
                } else {
                    "<w:p><w:r><w:t>X</w:t></w:r></w:p>"
                },
                body: r#"<wps:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/>"#,
            }),
        }
        .drawing()
    };
    let x_of = |mode: u32,
                h_from: &'static str,
                h_pt: i64,
                obs_wrap: &'static str,
                same_para: bool| {
        let obs = make_box("O", ("column", 10), 0, (60, 28), obs_wrap);
        let probe = make_box("X", (h_from, h_pt), 14, (40, 14), SQUARE_WRAP);
        let body = if same_para {
            format!("<w:p>{exact}<w:r>{obs}</w:r><w:r>{probe}</w:r><w:r><w:t>A</w:t></w:r></w:p>")
        } else {
            format!(
                "<w:p>{exact}<w:r>{obs}</w:r><w:r><w:t>A</w:t></w:r></w:p><w:p>{exact}<w:r>{probe}</w:r></w:p>"
            )
        };
        let pass = crate::layout::testing::passes_mode(&body, Some(mode));
        find(&pass.list, 'X').1
    };
    let m15 = x_of(15, "column", -30, SQUARE_WRAP, false);
    let m14 = x_of(14, "column", -30, SQUARE_WRAP, false);
    let m12 = x_of(12, "column", -30, SQUARE_WRAP, false);
    let shifted_ref = x_of(14, "column", 40, "<wp:wrapNone/>", false);
    // Modes 14 and 12 shift `column`-relative anchors beside an earlier left wrap by its wrap edge (70 pt: -30 + 70 = +40 pt).
    assert_eq!(m14, shifted_ref);
    assert_eq!(m12, m14);
    assert_ne!(m15, m14);
    // `margin`-relative, `wrapNone` obstacles, and same-paragraph obstacles do not shift.
    assert_eq!(x_of(14, "margin", -30, SQUARE_WRAP, false), m15);
    assert_eq!(x_of(14, "column", -30, "<wp:wrapNone/>", false), m15);
    assert_eq!(x_of(14, "column", -30, SQUARE_WRAP, true), m15);
}

fn column_shift_box(label: &str, across: (&str, i64), size: (i64, i64), wrap: &str) -> String {
    let pt = |n: i64| n * 12_700;
    let blocks = format!("<w:p><w:r><w:t>{label}</w:t></w:r></w:p>");
    AnchoredShape {
        across: (across.0, pt(across.1)),
        down: ("paragraph", 0),
        size: (pt(size.0), pt(size.1)),
        wrap,
        outline: None,
        text: Some(ShapeText {
            blocks: &blocks,
            body: r#"<wps:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/>"#,
        }),
    }
    .drawing()
}

#[test]
fn shifts_legacy_same_para_wrap_none_column_anchor_in_either_order() {
    let obs = column_shift_box("O", ("column", 10), (60, 28), SQUARE_WRAP);
    let probe_none = column_shift_box("X", ("column", 20), (40, 14), "<wp:wrapNone/>");
    let probe_sq = column_shift_box("X", ("column", 20), (40, 14), SQUARE_WRAP);
    let x_of = |mode: u32, runs: &str| {
        let body = format!("<w:p>{runs}<w:r><w:t>A</w:t></w:r></w:p>");
        find(
            &crate::layout::testing::passes_mode(&body, Some(mode)).list,
            'X',
        )
        .1
    };
    let probe_first = format!("<w:r>{probe_none}</w:r><w:r>{obs}</w:r>");
    let obs_first = format!("<w:r>{obs}</w:r><w:r>{probe_none}</w:r>");
    let wrapped = format!("<w:r>{probe_sq}</w:r><w:r>{obs}</w:r>");
    let m15 = x_of(15, &probe_first);
    let shifted_ref = x_of(
        14,
        &format!(
            "<w:r>{}</w:r>",
            column_shift_box("X", ("column", 90), (40, 14), "<wp:wrapNone/>")
        ),
    );
    // In modes below 15, a same-paragraph wrapNone column anchor shifts by the left wrap edge
    // regardless of XML order, while a same-paragraph wrapSquare anchor and mode 15 do not.
    assert_eq!(x_of(14, &probe_first), shifted_ref);
    assert_eq!(x_of(12, &probe_first), shifted_ref);
    assert_eq!(x_of(14, &obs_first), shifted_ref);
    assert_eq!(x_of(14, &wrapped), m15);
    assert_ne!(m15, shifted_ref);
}

#[test]
fn shifts_legacy_column_anchor_in_body_and_header_table_cells_only() {
    use crate::layout::testing::{NORMAL, lay_out_with_header};
    let obs = column_shift_box("O", ("column", 10), (60, 28), SQUARE_WRAP);
    let probe = column_shift_box("X", ("column", 20), (40, 14), "<wp:wrapNone/>");
    let cell = |inner: &str| {
        format!(
            concat!(
                r#"<w:tbl><w:tblPr><w:tblW w:w="7200" w:type="dxa"/><w:tblLayout w:type="fixed"/>"#,
                r#"<w:tblCellMar><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr>"#,
                r#"<w:tblGrid><w:gridCol w:w="7200"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="7200" w:type="dxa"/></w:tcPr>"#,
                "{}</w:tc></w:tr></w:tbl>"
            ),
            inner
        )
    };
    let same_para = format!("<w:p><w:r>{probe}</w:r><w:r>{obs}</w:r><w:r><w:t>A</w:t></w:r></w:p>");
    let two_paras =
        format!("<w:p><w:r>{obs}</w:r><w:r><w:t>A</w:t></w:r></w:p><w:p><w:r>{probe}</w:r></w:p>");
    let body_cell_same = cell(&same_para);
    let body_cell_two = cell(&two_paras);
    let x_body = |mode: u32, xml: &str| {
        find(
            &crate::layout::testing::passes_mode(xml, Some(mode)).list,
            'X',
        )
        .1
    };
    let x_hdr = |mode: u32, hdr: &str| {
        find(
            &lay_out_with_header(
                "<w:p><w:r><w:t>z</w:t></w:r></w:p>",
                NORMAL,
                Some(mode),
                Some(hdr),
            ),
            'X',
        )
        .1
    };
    let unshifted = x_body(15, &body_cell_same);
    let shifted = x_body(
        14,
        &cell(&format!(
            "<w:p><w:r>{}</w:r></w:p>",
            column_shift_box("X", ("column", 90), (40, 14), "<wp:wrapNone/>")
        )),
    );
    assert_eq!(x_body(14, &body_cell_same), shifted);
    assert_eq!(x_body(14, &body_cell_two), shifted);
    assert_eq!(x_hdr(14, &body_cell_same), shifted);
    assert_eq!(x_hdr(15, &body_cell_same), unshifted);
    // Non-cell header paragraphs do not shift in mode 14.
    assert_eq!(x_hdr(14, &same_para), unshifted);
    assert_eq!(x_hdr(14, &two_paras), unshifted);
}

#[test]
fn sizes_wrap_none_empty_space_only_and_custom_geom_shapes() {
    let shape_width = |geom: &str, blocks: &str| {
        let cx = 120 * 12_700;
        let cy = 36 * 12_700;
        let drawing = format!(
            concat!(
                r#"<w:drawing><wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="1" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1">"#,
                r#"<wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="page"><wp:posOffset>914400</wp:posOffset></wp:positionH>"#,
                r#"<wp:positionV relativeFrom="page"><wp:posOffset>457200</wp:posOffset></wp:positionV>"#,
                r#"<wp:extent cx="{cx}" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapNone/>"#,
                r#"<wp:docPr id="1" name="S1"/><wp:cNvGraphicFramePr/>"#,
                r#"<a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">"#,
                r#"<wps:wsp xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">"#,
                r#"<wps:cNvSpPr/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>"#,
                r#"{geom}<a:solidFill><a:srgbClr val="808080"/></a:solidFill><a:ln><a:noFill/></a:ln></wps:spPr>"#,
                r#"<wps:txbx><w:txbxContent>{blocks}</w:txbxContent></wps:txbx>"#,
                r#"<wps:bodyPr wrap="none" lIns="91440" tIns="45720" rIns="91440" bIns="45720"><a:noAutofit/></wps:bodyPr>"#,
                "</wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing>",
            ),
            cx = cx,
            cy = cy,
            geom = geom,
            blocks = blocks,
        );
        let body = format!("<w:p><w:r>{drawing}</w:r></w:p>");
        let pass = crate::layout::testing::passes_mode(&body, Some(15));
        let mut min_x = Length::from_units(i64::MAX);
        let mut max_x = Length::from_units(i64::MIN);
        for item in pass.list.pages()[0].items() {
            match item {
                f_office_paint::Item::Rect(rect) => {
                    min_x = min_x.min(rect.x);
                    max_x = max_x.max(rect.x + rect.width);
                }
                f_office_paint::Item::Path(path) => {
                    for cmd in &path.commands {
                        match *cmd {
                            f_office_paint::PathCommand::MoveTo(p)
                            | f_office_paint::PathCommand::LineTo(p) => {
                                min_x = min_x.min(p.x);
                                max_x = max_x.max(p.x);
                            }
                            f_office_paint::PathCommand::QuadTo(a, b) => {
                                for p in [a, b] {
                                    min_x = min_x.min(p.x);
                                    max_x = max_x.max(p.x);
                                }
                            }
                            f_office_paint::PathCommand::CubicTo(a, b, c) => {
                                for p in [a, b, c] {
                                    min_x = min_x.min(p.x);
                                    max_x = max_x.max(p.x);
                                }
                            }
                            f_office_paint::PathCommand::Close => {}
                        }
                    }
                }
                _ => {}
            }
        }
        max_x - min_x
    };
    let rect = r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#;
    let cust_arrow = concat!(
        "<a:custGeom><a:avLst/><a:gdLst>",
        r#"<a:gd name="g0" fmla="*/ w 1 4"/><a:gd name="g1" fmla="*/ w 3 4"/>"#,
        r#"</a:gdLst><a:rect l="g0" t="0" r="g1" b="h"/>"#,
        r#"<a:pathLst><a:path w="21600" h="21600"><a:moveTo><a:pt x="0" y="0"/></a:moveTo>"#,
        r#"<a:lnTo><a:pt x="21600" y="0"/></a:lnTo><a:lnTo><a:pt x="21600" y="21600"/></a:lnTo>"#,
        r#"<a:lnTo><a:pt x="0" y="21600"/></a:lnTo><a:close/></a:path></a:pathLst></a:custGeom>"#,
    );
    let insets_twips = (Length::from_emus(91_440).unwrap() * 2).up_to_whole(Length::UNITS_PER_TWIP);
    // Empty paragraph measures the pilcrow (`¶`) in the mark font (non-zero, wider than insets alone).
    let w_empty = shape_width(rect, "<w:p/>");
    assert!(w_empty > insets_twips);
    // Space-only paragraph keeps a single space's advance (independent of space count).
    let w_one_space = shape_width(
        rect,
        r#"<w:p><w:r><w:t xml:space="preserve"> </w:t></w:r></w:p>"#,
    );
    let w_five_spaces = shape_width(
        rect,
        r#"<w:p><w:r><w:t xml:space="preserve">     </w:t></w:r></w:p>"#,
    );
    assert!(w_one_space > insets_twips);
    assert_eq!(w_one_space, w_five_spaces);
    // Custom geometry `a:rect` adds its horizontal margins (30 + 30 = 60 pt on a 120 pt box).
    let w_cust_empty = shape_width(cust_arrow, "<w:p/>");
    assert_eq!(w_cust_empty - w_empty, Length::from_points(60).unwrap());
}

#[test]
fn draws_pic_sppr_solid_and_group_fill_behind_picture() {
    let ext = r#"<a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="508000"/>"#;
    let body = format!(
        r#"<w:p><w:r><w:drawing><wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="1" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="page"><wp:posOffset>914400</wp:posOffset></wp:positionH><wp:positionV relativeFrom="page"><wp:posOffset>914400</wp:posOffset></wp:positionV><wp:extent cx="1270000" cy="508000"/><wp:wrapNone/><wp:docPr id="1" name="G1"/><wp:cNvGraphicFramePr/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup"><wpg:wgp xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup"><wpg:cNvGrpSpPr/><wpg:grpSpPr>{ext}<a:chOff x="0" y="0"/><a:chExt cx="1270000" cy="508000"/></a:xfrm><a:solidFill><a:srgbClr val="4F81BD"/></a:solidFill></wpg:grpSpPr><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:nvPicPr><pic:cNvPr id="2" name="P1"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:embed="rIdPic1"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr>{ext}</a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:grpFill/></pic:spPr></pic:pic></wpg:wgp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p>"#
    );
    let pass = crate::layout::testing::passes_mode(&body, Some(15));
    let expected = f_office_paint::Rgb {
        r: 0x4F,
        g: 0x81,
        b: 0xBD,
    };
    let has_fill = pass.list.pages()[0].items().iter().any(|item| match item {
        f_office_paint::Item::Rect(rect) => rect.color == expected,
        f_office_paint::Item::Path(path) => path.color == expected,
        _ => false,
    });
    assert!(
        has_fill,
        "expected inherited #4F81BD group fill behind grouped pic:pic"
    );
}

fn shape_y_span(page: &f_office_paint::Page) -> ((Length, Length), Vec<Length>) {
    let mut rect: Option<(Length, Length)> = None;
    let mut baselines = Vec::new();
    for item in page.painted() {
        match item {
            f_office_paint::Painted::Rect(r) if rect.is_none() => rect = Some((r.y, r.height)),
            f_office_paint::Painted::Path(p) if rect.is_none() => {
                let ys = p.commands.iter().filter_map(|cmd| match *cmd {
                    f_office_paint::PathCommand::MoveTo(pt)
                    | f_office_paint::PathCommand::LineTo(pt) => Some(pt.y),
                    _ => None,
                });
                let min_y = ys.clone().min().unwrap();
                let max_y = ys.max().unwrap();
                rect = Some((min_y, max_y - min_y));
            }
            f_office_paint::Painted::Glyphs(run) => {
                if let Some(g) = run.glyphs.first() {
                    baselines.push(g.y);
                }
            }
            _ => {}
        }
    }
    (rect.expect("shape fill rect"), baselines)
}

fn run_autofit_box(
    cy: i64,
    (tins, bins): (i64, i64),
    lines: usize,
    autofit: &str,
    align: &str,
    anchor: &str,
) -> ((Length, Length), Vec<Length>) {
    let paras = r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:t>L</w:t></w:r></w:p>"#
        .repeat(lines);
    let body = format!(
        concat!(
            r#"<w:p><w:r><w:drawing><wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
            r#"distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="1" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1">"#,
            r#"<wp:simplePos x="0" y="0"/>"#,
            r#"<wp:positionH relativeFrom="page"><wp:align>center</wp:align></wp:positionH>"#,
            r#"<wp:positionV relativeFrom="page"><wp:align>{align}</wp:align></wp:positionV>"#,
            r#"<wp:extent cx="2540000" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapNone/>"#,
            r#"<wp:docPr id="1" name="TB"/><wp:cNvGraphicFramePr/>"#,
            r#"<a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">"#,
            r#"<a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">"#,
            r#"<wps:wsp xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">"#,
            r#"<wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2540000" cy="{cy}"/></a:xfrm>"#,
            r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="D9E1F2"/></a:solidFill><a:ln><a:noFill/></a:ln></wps:spPr>"#,
            r#"<wps:txbx><w:txbxContent>{paras}</w:txbxContent></wps:txbx>"#,
            r#"<wps:bodyPr wrap="none" lIns="0" tIns="{tins}" rIns="0" bIns="{bins}" anchor="{anchor}">{autofit}</wps:bodyPr>"#,
            r#"</wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p>"#,
        ),
        cy = cy,
        tins = tins,
        bins = bins,
        paras = paras,
        autofit = autofit,
        align = align,
        anchor = anchor,
    );
    let pass = crate::layout::testing::passes_mode(&body, Some(15));
    shape_y_span(&pass.list.pages()[0])
}

#[test]
fn autofit_textbox_vertical_align_uses_fitted_height() {
    let page_h = Length::from_points(792).unwrap();
    let (cy60, ins15) = (60 * 12_700, 15 * 12_700);

    // Shrinking auto-fit box with align="bottom" lands at the bottom of the page regardless of anchor.
    let ((y_fit_box, h_fit_box), y_fit_b) =
        run_autofit_box(cy60, (0, ins15), 1, "<a:spAutoFit/>", "bottom", "b");
    let (_, y_fit_t) = run_autofit_box(cy60, (0, ins15), 1, "<a:spAutoFit/>", "bottom", "t");
    assert_eq!(y_fit_box + h_fit_box, page_h);
    assert!(h_fit_box < Length::from_points(60).unwrap());
    assert_eq!(y_fit_b, y_fit_t);

    // Fixed-height noAutofit control with anchor="t" keeps declared 60 pt height.
    let ((_, h_nofit), y_nofit) =
        run_autofit_box(cy60, (0, ins15), 1, "<a:noAutofit/>", "bottom", "t");
    assert_eq!(h_nofit, Length::from_points(60).unwrap());
    assert!(y_fit_b[0] > y_nofit[0]);

    // Center-aligned auto-fit box centers its fitted height on the page.
    let ((y_ctr, h_ctr), _) = run_autofit_box(cy60, (0, ins15), 1, "<a:spAutoFit/>", "center", "t");
    assert_eq!(
        (h_ctr, y_ctr),
        (h_fit_box, (page_h - h_ctr).div_toward_zero(2))
    );
}

#[test]
fn autofit_textbox_grow_and_inset_cap_vertical_align() {
    let page_h = Length::from_points(792).unwrap();
    let (cy60, cy20, cy10) = (60 * 12_700, 20 * 12_700, 10 * 12_700);
    let (ins15, ins8) = (15 * 12_700, 8 * 12_700);

    // Growing auto-fit box (bIns <= cy) lands flush at the bottom with the last line matching 1-line box.
    let (_, y_one) = run_autofit_box(cy60, (0, ins15), 1, "<a:spAutoFit/>", "bottom", "t");
    let ((y_grow, h_grow), y_grow_lines) =
        run_autofit_box(cy20, (0, ins15), 3, "<a:spAutoFit/>", "bottom", "t");
    assert_eq!(y_grow + h_grow, page_h);
    assert_eq!((y_grow_lines.len(), y_grow_lines[2]), (3, y_one[0]));

    // When tIns + bIns > cy (16 pt > 10 pt), vertical inset contribution caps at cy (5 pt shorter than bIns=15).
    let ((y_clamped, h_clamped), _) =
        run_autofit_box(cy10, (ins8, ins8), 3, "<a:spAutoFit/>", "bottom", "t");
    assert_eq!(
        (y_clamped + h_clamped, h_grow - h_clamped),
        (page_h, Length::from_points(5).unwrap())
    );
}

#[test]
fn negative_indents_do_not_create_wrap_strips_outside_column() {
    let run = |cx: i64, ph: &str, (ind_l, ind_r): (i64, i64)| {
        let body = format!(
            concat!(
                r#"<w:p><w:pPr><w:ind w:left="{ind_l}" w:right="{ind_r}"/></w:pPr>"#,
                r#"<w:r><w:drawing><wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
                r#"distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="1" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1">"#,
                r#"<wp:simplePos x="0" y="0"/>{ph}"#,
                r#"<wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV>"#,
                r#"<wp:extent cx="{cx}" cy="508000"/><wp:effectExtent l="0" t="0" r="0" b="0"/>"#,
                r#"<wp:wrapSquare wrapText="bothSides"/><wp:docPr id="1" name="S"/><wp:cNvGraphicFramePr/>"#,
                r#"<a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">"#,
                r#"<a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">"#,
                r#"<wps:wsp xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">"#,
                r#"<wps:cNvSpPr/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="508000"/></a:xfrm>"#,
                r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:bodyPr/></wps:wsp>"#,
                r#"</a:graphicData></a:graphic></wp:anchor></w:drawing></w:r><w:r><w:t>X</w:t></w:r></w:p>"#,
            ),
            cx = cx,
            ph = ph,
            ind_l = ind_l,
            ind_r = ind_r,
        );
        let pass = crate::layout::testing::passes_mode(&body, Some(15));
        let (_, x, y) = find_all(&pass.list, 'X')[0];
        (x, y)
    };
    let full = 5_943_600; // 468 pt = full Letter margin width
    let ph_left = r#"<wp:positionH relativeFrom="margin"><wp:align>left</wp:align></wp:positionH>"#;
    let ph_right =
        r#"<wp:positionH relativeFrom="margin"><wp:align>right</wp:align></wp:positionH>"#;

    // Full-column wrap pushes text below the drawing even with -54 pt right or left indent,
    // while a partial-column wrap on the right keeps room inside the column and preserves -54 pt left indent.
    let (_, y_neg_r) = run(full, ph_left, (0, -1080));
    let (_, y_neg_l) = run(full, ph_left, (-1080, 0));
    let (x_partial_l, y_partial_l) = run(2_540_000, ph_right, (-1080, 0));
    assert!(y_neg_r > y_partial_l && y_neg_l > y_partial_l);
    assert!(x_partial_l < Length::from_points(72).unwrap().units());
}

#[test]
fn keeps_sizerelv_effect_top_offset_when_spautofit_overrides_height() {
    let run = |rel_v: &str| {
        let body = format!(
            concat!(
                r#"<w:p><w:r><w:drawing><wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
                r#"xmlns:wp14="http://schemas.microsoft.com/office/word/2010/wordprocessingDrawing" "#,
                r#"distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="1" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1">"#,
                r#"<wp:simplePos x="0" y="0"/>"#,
                r#"<wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH>"#,
                r#"<wp:positionV relativeFrom="paragraph"><wp:posOffset>203200</wp:posOffset></wp:positionV>"#,
                r#"<wp:extent cx="2286000" cy="1016000"/><wp:effectExtent l="63500" t="63500" r="63500" b="63500"/>"#,
                r#"<wp:wrapTopAndBottom/><wp:docPr id="1" name="B"/><wp:cNvGraphicFramePr/>"#,
                r#"<a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">"#,
                r#"<a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">"#,
                r#"<wps:wsp xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">"#,
                r#"<wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2286000" cy="1016000"/></a:xfrm>"#,
                r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr>"#,
                r#"<wps:txbx><w:txbxContent><w:p><w:r><w:t>B</w:t></w:r></w:p></w:txbxContent></wps:txbx>"#,
                r#"<wps:bodyPr lIns="91440" tIns="45720" rIns="91440" bIns="45720" anchor="t"><a:spAutoFit/></wps:bodyPr></wps:wsp>"#,
                r#"</a:graphicData></a:graphic>{rel_v}</wp:anchor></w:drawing></w:r><w:r><w:t>A</w:t></w:r></w:p><w:p><w:r><w:t>Z</w:t></w:r></w:p>"#,
            ),
            rel_v = rel_v,
        );
        let pass = crate::layout::testing::passes_mode(&body, Some(15));
        (find(&pass.list, 'B').2, find(&pass.list, 'Z').2)
    };
    let five_pt = du(5 * 20);
    let (b_none, z_none) = run("");
    let (b_zero, z_zero) = run(
        r#"<wp14:sizeRelV relativeFrom="margin"><wp14:pctHeight>0</wp14:pctHeight></wp14:sizeRelV>"#,
    );
    let (b_rel, z_rel) = run(
        r#"<wp14:sizeRelV relativeFrom="margin"><wp14:pctHeight>20000</wp14:pctHeight></wp14:sizeRelV>"#,
    );
    assert_eq!((b_zero, z_zero), (b_none, z_none));
    assert_eq!(b_rel - b_none, five_pt);
    assert_eq!(z_rel - z_none, five_pt);
}

#[test]
fn shape_layout_like_ww8_suppresses_vml_stroke_wrap_padding_before_mode_15() {
    let run = |mode: u32, ww8: bool, pict: &str| {
        let body_xml = format!(
            concat!(
                r#"<w:body xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" "#,
                r#"xmlns:v="urn:schemas-microsoft-com:vml" "#,
                r#"xmlns:w10="urn:schemas-microsoft-com:office:word">"#,
                r#"<w:p><w:r><w:t>A</w:t></w:r></w:p>"#,
                r#"<w:p><w:pPr><w:spacing w:before="200"/></w:pPr><w:r><w:pict>{pict}</w:pict></w:r></w:p>"#,
                r#"<w:p><w:r><w:t>Z</w:t></w:r></w:p>"#,
                r#"</w:body>"#,
            ),
            pict = pict,
        );
        let doc = crate::layout::testing::parse(&body_xml);
        let mode_rules =
            crate::mode::ModeRules::of(crate::mode::CompatibilityMode::read(Some(i64::from(mode))));
        let mut reader = crate::reader::PartReader::new(&doc);
        let body = crate::body::Body::read(
            &mut reader,
            doc.root().unwrap(),
            (crate::reader::settings::ReaderSettings::base(), mode_rules),
        );
        let styles_doc = crate::layout::testing::parse(&format!(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults><w:rPrDefault/><w:pPrDefault/></w:docDefaults>{NORMAL}</w:styles>"#
        ));
        let styles = Styles::read(
            &mut crate::reader::PartReader::new(&styles_doc),
            styles_doc.root().unwrap(),
        );
        let settings = Settings {
            mode_rules,
            shape_layout_like_ww8: if ww8 {
                crate::styles::ShapeLayoutLikeWw8::On
            } else {
                crate::styles::ShapeLayoutLikeWw8::Off
            },
            ..Settings::default()
        };
        let theme = Theme::default();
        let table = FontTable::default();
        let sections =
            crate::layout::testing::sections_of(&body, &crate::layout::Stories::default());
        let context = base_context(&styles, &settings);
        let stories = context.for_stories();
        let list = Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(&Fake, &theme, &table, &ShaperSettings::base()),
        )
        .run_with_wraps(&body)
        .list;
        find(&list, 'Z').2
    };
    let line = r#"<v:line style="position:absolute" from="0pt,20pt" to="400pt,20pt" strokeweight="2.52pt"><w10:wrap type="topAndBottom"/></v:line>"#;
    let rect = r#"<v:rect style="position:absolute;margin-top:20pt;width:400pt;height:20pt" strokeweight="4pt"><w10:wrap type="topAndBottom"/></v:rect>"#;
    let rect_unstroked = r#"<v:rect style="position:absolute;margin-top:20pt;width:400pt;height:20pt" stroked="f"><w10:wrap type="topAndBottom"/></v:rect>"#;

    // Mode 14 + shapeLayoutLikeWW8 skips stroke padding (matching unstroked v:rect) and skips zero-height v:line wrap.
    assert_eq!(run(14, true, rect), run(14, false, rect_unstroked));
    assert!(run(14, false, rect) > run(14, true, rect));
    assert!(run(14, true, line) < run(14, false, line));
    // Mode 15 ignores shapeLayoutLikeWW8 and keeps the stroked pixel-grid wrap padding.
    assert_eq!(run(15, true, line), run(15, false, line));
    assert_eq!(run(15, true, rect), run(15, false, rect));
}

fn exact_box_drawing(down: (&str, i64), size: (i64, i64), wrap: &str, label: &str) -> String {
    const EMU_PER_PT: i64 = 12_700;
    let blocks = format!(
        r#"<w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>{label}</w:t></w:r></w:p>"#
    );
    AnchoredShape {
        across: ("margin", 0),
        down: (down.0, down.1 * EMU_PER_PT),
        size: (size.0 * EMU_PER_PT, size.1 * EMU_PER_PT),
        wrap,
        outline: None,
        text: Some(ShapeText {
            blocks: &blocks,
            body: r#"<wps:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/>"#,
        }),
    }
    .drawing()
}

fn exact_para(extra: &str, text: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact"/></w:pPr>{extra}<w:r><w:t>{text}</w:t></w:r></w:p>"#
    )
}

fn stacked_full_width_boxes() -> String {
    format!(
        "<w:r>{}</w:r><w:r>{}</w:r><w:r>{}</w:r>",
        exact_box_drawing(("paragraph", 0), (468, 210), SQUARE_WRAP, "B"),
        exact_box_drawing(("paragraph", 205), (468, 210), SQUARE_WRAP, "C"),
        exact_box_drawing(("paragraph", 410), (468, 215), SQUARE_WRAP, "D"),
    )
}

#[test]
fn wrap_pushed_anchor_paragraph_moves_with_own_drawings_across_modes() {
    use crate::layout::testing::passes_mode;
    let stacked = stacked_full_width_boxes();
    let stacked_body = format!(
        "{}{}{}",
        exact_para("", "A"),
        exact_para(&stacked, "E"),
        exact_para("", "Z"),
    );
    for mode in [12, 14, 15] {
        let pass = passes_mode(&stacked_body, Some(mode));
        let pages = (
            find(&pass.list, 'A').0,
            find(&pass.list, 'B').0,
            find(&pass.list, 'E').0,
            find(&pass.list, 'Z').0,
        );
        assert_eq!(pages, (0, 1, 1, 2), "mode {mode}");
    }

    let tb = format!(
        "<w:r>{}</w:r>",
        exact_box_drawing(("paragraph", 0), (100, 625), "<wp:wrapTopAndBottom/>", "B")
    );
    let page_sq = format!(
        "<w:r>{}</w:r>",
        exact_box_drawing(("page", 84), (468, 625), SQUARE_WRAP, "B")
    );
    for wrap in [tb, page_sq] {
        let body = format!(
            "{}{}{}",
            exact_para("", "A"),
            exact_para(&wrap, ""),
            exact_para("", "Z"),
        );
        let pass = passes_mode(&body, Some(15));
        let pages = (
            find(&pass.list, 'A').0,
            find(&pass.list, 'B').0,
            find(&pass.list, 'Z').0,
        );
        assert_eq!(pages, (0, 1, 2));
    }
}

#[test]
fn wrap_pushed_anchor_paragraph_moves_with_earlier_wraps_and_keep_next() {
    use crate::layout::testing::passes_mode;
    let blocker = format!(
        "<w:r>{}</w:r>",
        exact_box_drawing(("paragraph", 15), (468, 625), SQUARE_WRAP, "B")
    );
    let pair = format!(
        "<w:r>{}</w:r><w:r>{}</w:r>",
        exact_box_drawing(("paragraph", 20), (100, 50), SQUARE_WRAP, "C"),
        exact_box_drawing(("paragraph", 100), (100, 50), "<wp:wrapNone/>", "D"),
    );
    let earlier_body = format!(
        "{}{}{}",
        exact_para(&blocker, "A"),
        exact_para(&pair, "E"),
        exact_para("", "Z"),
    );
    for mode in [14, 15] {
        let pass = passes_mode(&earlier_body, Some(mode));
        let pages = (
            find(&pass.list, 'A').0,
            find(&pass.list, 'B').0,
            find(&pass.list, 'C').0,
            find(&pass.list, 'D').0,
            find(&pass.list, 'E').0,
        );
        assert_eq!(pages, (0, 0, 1, 1, 1), "mode {mode}");
    }

    let kept = r#"<w:p><w:pPr><w:keepNext/><w:spacing w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>K</w:t></w:r></w:p>"#;
    let stacked = stacked_full_width_boxes();
    let keep_body = format!(
        "{}{kept}{}{}",
        exact_para("", "A"),
        exact_para(&stacked, ""),
        exact_para("", "Z"),
    );
    let keep_pass = passes_mode(&keep_body, Some(15));
    let pages = (
        find(&keep_pass.list, 'A').0,
        find(&keep_pass.list, 'K').0,
        find(&keep_pass.list, 'B').0,
        find(&keep_pass.list, 'Z').0,
    );
    assert_eq!(pages, (0, 1, 2, 3));
}

#[test]
fn first_anchor_paragraph_on_empty_page_stays_with_its_drawings() {
    use crate::layout::testing::passes_mode;
    let blocker = format!(
        "<w:r>{}</w:r>",
        exact_box_drawing(("paragraph", 0), (468, 640), SQUARE_WRAP, "B")
    );
    let body = format!(
        r#"<w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact"/></w:pPr>{blocker}<w:r><w:t>A</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>Z</w:t></w:r></w:p>"#
    );
    for mode in [14, 15] {
        let pass = passes_mode(&body, Some(mode));
        assert_eq!(
            (
                find(&pass.list, 'A').0,
                find(&pass.list, 'B').0,
                find(&pass.list, 'Z').0,
            ),
            (0, 0, 1),
            "mode {mode}",
        );
    }
}

fn split_para_with_anchor_on_line(anchor_line: usize, rel_v: &str) -> String {
    let drawing = exact_box_drawing((rel_v, 40), (150, 140), SQUARE_WRAP, "B");
    let mut runs = String::new();
    for i in 0..7usize {
        let ch = char::from(b'1' + u8::try_from(i).unwrap_or(0));
        if i == anchor_line {
            let _ = std::fmt::Write::write_fmt(
                &mut runs,
                format_args!("<w:r>{drawing}</w:r><w:r><w:t>{ch}</w:t></w:r>"),
            );
        } else {
            let _ =
                std::fmt::Write::write_fmt(&mut runs, format_args!("<w:r><w:t>{ch}</w:t></w:r>"));
        }
        if i < 6 {
            runs.push_str("<w:r><w:br/></w:r>");
        }
    }
    format!(r#"<w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact"/></w:pPr>{runs}</w:p>"#)
}

#[test]
fn later_line_overflowing_anchor_splits_at_anchor_line_instead_of_moving_whole_paragraph() {
    use crate::layout::testing::{on_base_with, passes_mode_on};
    let lay = |body: &str| {
        passes_mode_on(body, Some(15), || {
            on_base_with(|p| p.with_variant(crate::quirks::FromLine::LineTop))
        })
    };
    let mut fillers = String::new();
    for _ in 0..50 {
        fillers.push_str(
            r#"<w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>F</w:t></w:r></w:p>"#,
        );
    }
    let after = exact_para("", "Z");

    // Anchor on line 7 (naturally on page 2): lines 1..4 stay on page 1, box lands on page 2.
    let late_body = format!(
        "{fillers}{}{after}",
        split_para_with_anchor_on_line(6, "paragraph")
    );
    let late = lay(&late_body);
    let late_pages = (
        find(&late.list, '1').0,
        find(&late.list, '4').0,
        find(&late.list, '5').0,
        find(&late.list, 'B').0,
    );
    assert_eq!(late_pages, (0, 0, 1, 1));

    // Anchor on line 3 (still on page 1): lines 1..2 stay on page 1, line 3+ and box move to page 2.
    for rel_v in ["paragraph", "line"] {
        let mid_body = format!(
            "{fillers}{}{after}",
            split_para_with_anchor_on_line(2, rel_v)
        );
        let mid = lay(&mid_body);
        let mid_pages = (
            find(&mid.list, '1').0,
            find(&mid.list, '2').0,
            find(&mid.list, '3').0,
            find(&mid.list, 'B').0,
        );
        assert_eq!(mid_pages, (0, 0, 1, 1), "rel_v={rel_v}");
    }

    // Anchor on line 1: whole paragraph moves to page 2 with its box.
    let first_body = format!(
        "{fillers}{}{after}",
        split_para_with_anchor_on_line(0, "paragraph")
    );
    let first = lay(&first_body);
    assert_eq!((find(&first.list, '1').0, find(&first.list, 'B').0), (1, 1));
}

#[test]
fn wraps_outside_column_do_not_affect_line_stepping_side_choice_or_bands() {
    use crate::layout::testing::{on_base_with, passes_mode_on};
    let lay = |body: &str| {
        passes_mode_on(body, Some(15), || {
            on_base_with(|p| p.with_variant(crate::quirks::BlockedLines::LineSteps))
        })
    };
    let cols2 = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/><w:cols w:num="2" w:space="720"/></w:sectPr>"#;
    let box_xml = |x_emu: i64, y_emu: i64, cx_emu: i64, cy_emu: i64, wrap: &str| {
        format!(
            concat!(
                r#"<w:r><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="1" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1">"#,
                r#"<wp:simplePos x="0" y="0"/>"#,
                r#"<wp:positionH relativeFrom="page"><wp:posOffset>{x_emu}</wp:posOffset></wp:positionH>"#,
                r#"<wp:positionV relativeFrom="paragraph"><wp:posOffset>{y_emu}</wp:posOffset></wp:positionV>"#,
                r#"<wp:extent cx="{cx_emu}" cy="{cy_emu}"/>"#,
                r#"<wp:effectExtent l="0" t="0" r="0" b="0"/>{wrap}<wp:docPr id="1" name="B"/><wp:cNvGraphicFramePr/>"#,
                r#"</wp:anchor></w:drawing></w:r>"#,
            ),
            x_emu = x_emu,
            y_emu = y_emu,
            cx_emu = cx_emu,
            cy_emu = cy_emu,
            wrap = wrap,
        )
    };
    let line10 =
        r#"<w:pPr><w:spacing w:before="0" w:after="0" w:line="200" w:lineRule="exact"/></w:pPr>"#;

    // A wrapSquare in column 2 ending off-phase must not perturb line-stepping below a
    // full-column wrapThrough in column 1.
    let col2_sq = box_xml(
        4_318_000,
        171_450,
        2_032_000,
        762_000,
        r#"<wp:wrapSquare wrapText="bothSides"/>"#,
    );
    let col1_wt = box_xml(1_016_000, 127_000, 2_540_000, 1_447_800, THROUGH);
    let base_wt = lay(&format!(
        "<w:p>{line10}{col1_wt}<w:r><w:t>A</w:t></w:r></w:p><w:p>{line10}<w:r><w:t>Z</w:t></w:r></w:p>{cols2}"
    ));
    let with_c2 = lay(&format!(
        "<w:p>{line10}{col2_sq}{col1_wt}<w:r><w:t>A</w:t></w:r></w:p><w:p>{line10}<w:r><w:t>Z</w:t></w:r></w:p>{cols2}"
    ));
    assert_eq!(find(&with_c2.list, 'Z').2, find(&base_wt.list, 'Z').2);

    // A wrapTopAndBottom or wrapSquare(right) in column 2 must not push column 1 down.
    let plain = lay(&format!(
        "<w:p>{line10}<w:r><w:t>A</w:t></w:r></w:p><w:p>{line10}<w:r><w:t>Z</w:t></w:r></w:p>{cols2}"
    ));
    for wrap in [
        "<wp:wrapTopAndBottom/>",
        r#"<wp:wrapSquare wrapText="right"/>"#,
    ] {
        let c2 = box_xml(4_318_000, 127_000, 2_032_000, 1_016_000, wrap);
        let res = lay(&format!(
            "<w:p>{line10}{c2}<w:r><w:t>A</w:t></w:r></w:p><w:p>{line10}<w:r><w:t>Z</w:t></w:r></w:p>{cols2}"
        ));
        assert_eq!(find(&res.list, 'Z').2, find(&plain.list, 'Z').2, "{wrap}");
    }
}

/// The top of the outline of a rectangle 30 pt below its paragraph, centered across or 72 pt
/// right of the left margin, with an effect extent of `top` EMU at its top, in compatibility
/// mode `mode`, under `rule`.
fn effect_shape_top(mode: u32, centered: bool, top: i64, rule: AlignedEffectTop) -> i64 {
    let across = if centered {
        "<wp:align>center</wp:align>".to_owned()
    } else {
        format!("<wp:posOffset>{}</wp:posOffset>", 72 * 12_700)
    };
    let drawing = format!(
        r#"<w:drawing><wp:anchor xmlns:wp="{WP}" behindDoc="0" distL="0" distR="0" distT="0" distB="0"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="margin">{across}</wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>381000</wp:posOffset></wp:positionV><wp:extent cx="1828800" cy="254000"/><wp:effectExtent l="0" t="{top}" r="0" b="0"/><wp:wrapNone/><a:graphic xmlns:a="{A}"><a:graphicData><wps:wsp xmlns:wps="{WPS}"><wps:spPr><a:prstGeom prst="rect"/><a:ln w="12700"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:ln></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing>"#
    );
    let body = format!("<w:p><w:r>{drawing}</w:r><w:r><w:t>x</w:t></w:r></w:p>");
    let target = on_base_with(|p| p.with_variant(rule));
    let pass = pass_with(
        &body,
        (NORMAL, Some(mode)),
        None,
        Numbering::default(),
        target,
    );
    shape_top(&pass.list)
}

#[test]
fn lies_the_top_of_an_effect_extent_below_a_drawing_aligned_across_in_older_modes() {
    use AlignedEffectTop::{AllDrawings, VmlShadows};
    let top = 19_050;
    let shift = Length::from_emus(top).unwrap().units();
    // In modes below 15, a drawing aligned across and placed down by an offset lies the top of
    // its effect extent lower; in mode 15, placed across by an offset or only for VML shadows,
    // it keeps its place.
    let cases = [
        (14, true, AllDrawings, shift),
        (12, true, AllDrawings, shift),
        (15, true, AllDrawings, 0),
        (14, false, AllDrawings, 0),
        (14, true, VmlShadows, 0),
    ];
    for (mode, centered, rule, moved) in cases {
        let with = effect_shape_top(mode, centered, top, rule);
        let without = effect_shape_top(mode, centered, 0, rule);
        assert_eq!(
            with - without,
            moved,
            "mode {mode}, centered {centered}, {rule:?}"
        );
    }
}

/// The left and the top, in twips, of a filled VML rectangle without a line, `side` twips wide
/// and high, aligned to the start, the center or the end (`align`) of both axes of the margins,
/// under `rule`.
fn aligned_vml_rectangle(side: i64, align: Align, rule: VmlAlignedBox) -> (i64, i64) {
    let css = format!("{}.{:02}pt", side / 20, side % 20 * 5);
    let (across, down) = match align {
        Align::Center => ("center", "center"),
        Align::End => ("right", "bottom"),
        _ => ("left", "top"),
    };
    let body = format!(
        r##"<w:p><w:r><w:pict><v:rect xmlns:v="urn:schemas-microsoft-com:vml" style="position:absolute;margin-left:0;margin-top:0;width:{css};height:{css};mso-position-horizontal:{across};mso-position-horizontal-relative:margin;mso-position-vertical:{down};mso-position-vertical-relative:margin" fillcolor="#4472c4" stroked="f"/></w:pict></w:r><w:r><w:t>x</w:t></w:r></w:p>"##,
    );
    let pass = pass_with(
        &body,
        (NORMAL, Some(15)),
        None,
        Numbering::default(),
        on_base_with(|p| p.with_variant(rule)),
    );
    let corner = shape_corner(pass.list.pages()[0].items()).unwrap();
    let twip = Length::UNITS_PER_TWIP;
    (corner.0 / twip, corner.1 / twip)
}

/// The top left corner, in units, of the first rectangle or path of `items`, inside groups too.
fn shape_corner(items: &[f_office_paint::Item]) -> Option<(i64, i64)> {
    use f_office_paint::{Item, PathCommand};
    items.iter().find_map(|item| match item {
        Item::Rect(r) => Some((r.x.units(), r.y.units())),
        Item::Path(path) => {
            let points = path.commands.iter().filter_map(|c| match c {
                PathCommand::MoveTo(p) | PathCommand::LineTo(p) => Some((p.x.units(), p.y.units())),
                _ => None,
            });
            points.reduce(|a, b| (a.0.min(b.0), a.1.min(b.1)))
        }
        Item::Group(group) => shape_corner(&group.items),
        _ => None,
    })
}

#[test]
fn aligns_a_floating_vml_drawing_as_its_pixel_box_where_the_target_does() {
    use VmlAlignedBox::{PixelBox, Side};
    let margin = crate::params::DEFAULT_MARGIN.units() / Length::UNITS_PER_TWIP;
    let (page_width, page_height) = crate::params::DEFAULT_PAGE_SIZE;
    let span = |page: Length| page.units() / Length::UNITS_PER_TWIP - 2 * margin;
    let (across, down) = (span(page_width), span(page_height));
    // 9,025 twips take a pixel box of 9,030 twips, 602 pixels of 15 twips. The box is centered
    // with a half twip floored, and its end lies at the margin's end.
    let (side, boxed) = (9_025, 9_030);
    let centered = |span: i64, size: i64| margin + (span - size).div_euclid(2);
    assert_eq!(
        aligned_vml_rectangle(side, Align::Center, PixelBox),
        (centered(across, boxed), centered(down, boxed))
    );
    assert_eq!(
        aligned_vml_rectangle(side, Align::End, PixelBox),
        (margin + across - boxed, margin + down - boxed)
    );
    assert_eq!(
        aligned_vml_rectangle(side, Align::Start, PixelBox),
        (margin, margin)
    );
    // Without the rule, the rectangle takes the box across alone, from its look's room, and its
    // side down.
    assert_eq!(
        aligned_vml_rectangle(side, Align::Center, Side),
        (centered(across, boxed), centered(down, side))
    );
    // A side of whole pixels is its own box.
    assert_eq!(
        aligned_vml_rectangle(9_030, Align::Center, PixelBox),
        aligned_vml_rectangle(9_030, Align::Center, Side)
    );
}

#[test]
fn cuts_the_dashes_of_a_line_at_a_text_box_clip_as_its_filled_rectangles() {
    use f_office_paint::{FillRule, Group, GroupClip, GroupPlaces, Item, PathItem, Rect, Rgb};
    let rect = |x: i64| Rect {
        x: units(x),
        y: units(0),
        width: units(10),
        height: units(5),
        color: Rgb::BLACK,
    };
    let dashes = Item::Group(Group::of_dashes(
        vec![Item::Rect(rect(100)), Item::Rect(rect(120))],
        [units(100), units(0), units(40), units(5)],
        true,
    ));
    let path = Item::Path(PathItem {
        commands: Vec::new(),
        color: Rgb::BLACK,
        fill_rule: FillRule::NonZero,
    });
    let clip = GroupClip::rect(units(0), units(0), units(110), units(50));
    let wrapped = super::wrap_box_clipped(
        vec![Item::Rect(rect(0)), dashes.clone(), path.clone()],
        clip.clone(),
    );
    // The line's dashes lie under the text box's clip with the filled rectangle before them,
    // and the path stays uncut after them.
    let Some(Item::Group(cut)) = wrapped.first() else {
        panic!("no clip group first: {wrapped:?}");
    };
    assert_eq!(
        (cut.places, cut.clip.as_ref(), cut.items.as_slice()),
        (
            GroupPlaces::Page,
            Some(&clip),
            [Item::Rect(rect(0)), dashes].as_slice()
        )
    );
    assert_eq!(wrapped.get(1..), Some([path].as_slice()));
}

#[test]
fn cuts_the_waves_of_an_overflowing_text_box_with_its_text() {
    use crate::layout::EarlierPass;
    use crate::layout::testing::pass_on;
    use crate::quirks::{OffPageObjects, TextBoxClip, UnderlineForms};
    use f_office_paint::{Group, GroupPlaces, Item};

    let line = r#"<w:p><w:r><w:rPr><w:u w:val="wave"/></w:rPr><w:t>a</w:t></w:r></w:p>"#;
    let is_wave =
        |item: &&Item| matches!(item, Item::Group(group) if group.places == GroupPlaces::Points);
    // How many waves lie on the page itself, and how many under the clip of a box `top` points
    // down a page of 792 pt.
    let waves = |top: i64| {
        let shape = AnchoredShape {
            across: ("page", 1_270_000),
            down: ("page", top * 12_700),
            // 25 pt high, for three lines of 10 pt.
            size: (2_540_000, 317_500),
            wrap: "<wp:wrapNone/>",
            outline: None,
            text: Some(ShapeText {
                blocks: &line.repeat(3),
                body: r#"<wps:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/>"#,
            }),
        };
        let body = format!(
            r#"<w:p><w:r>{}</w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr>"#,
            shape.drawing()
        );
        let (device, quirks) = on_base_with(|p| {
            p.with_variant(TextBoxClip::InsideOutline)
                .with_variant(OffPageObjects::LeftOut)
        });
        let list = pass_on(
            &body,
            (NORMAL, None),
            None,
            Numbering::default(),
            (device, quirks, EarlierPass::default()),
            &(
                &Fake,
                ShaperSettings::base_with(|p| p.with_variant(UnderlineForms::ByKind)),
            ),
        )
        .list;
        let items = list.pages()[0].items();
        let clipped = |item: &Item| match item {
            Item::Group(Group { places, items, .. }) if *places == GroupPlaces::Page => {
                items.iter().filter(is_wave).count()
            }
            _ => 0,
        };
        (
            items.iter().filter(is_wave).count(),
            items.iter().map(clipped).sum::<usize>(),
        )
    };
    // The clip cuts the waves with the text, and a line below the page's foot is left out with
    // its wave.
    assert_eq!([waves(100), waves(777)], [(0, 3), (0, 2)]);
}

#[test]
fn a_grid_line_meets_wraps_over_its_text_from_mode_15() {
    // Under a 15 pt line grid a 16 pt line takes two steps (30 pt), and its text (baseline and
    // descent) ends about 23 pt below its top. A square wrap as wide as the page whose top lies
    // 26 pt below the paragraph's top leaves the line above it in mode 15 and pushes it below
    // in mode 14. An exact line of 30 pt meets the wrap over its whole height in both modes.
    const SINGLE: &str = r#"<w:pPr><w:spacing w:before="0" w:after="0"/></w:pPr>"#;
    const EXACT_30: &str =
        r#"<w:pPr><w:spacing w:before="0" w:after="0" w:line="600" w:lineRule="exact"/></w:pPr>"#;
    let y_of = |spacing: &str, mode: u32| {
        let shape = AnchoredShape {
            across: ("page", 0),
            down: ("paragraph", 26 * 12_700),
            size: (7_772_400, 914_400),
            wrap: r#"<wp:wrapSquare wrapText="bothSides"/>"#,
            outline: None,
            text: None,
        };
        let body = format!(
            concat!(
                r#"<w:p>{}<w:r>{}</w:r><w:r><w:rPr><w:sz w:val="32"/></w:rPr><w:t>x</w:t></w:r></w:p>"#,
                r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/><w:docGrid w:type="lines" w:linePitch="300"/></w:sectPr>"#,
            ),
            spacing,
            shape.drawing()
        );
        let pass = pass_with(
            &body,
            (NORMAL, Some(mode)),
            None,
            Numbering::default(),
            on_base_with(|p| p.with_variant(LineWrapBand::SingleLine)),
        );
        find(&pass.list, 'x').2
    };
    let first_line = du(1440 + 30 * 20);
    assert!(y_of(SINGLE, 15) < first_line);
    assert!(y_of(SINGLE, 14) > first_line);
    assert!(y_of(EXACT_30, 15) > first_line);
    assert_eq!(y_of(EXACT_30, 15), y_of(EXACT_30, 14));
}

fn draw_clipped_chart_box(
    height_tenths: i64,
    anchor: crate::floating::TextAnchor,
) -> (Vec<f_office_paint::Item>, Vec<crate::layout::PlacedLine>) {
    use crate::body::{Block, Content, Paragraph, Run};
    use crate::floating::{BoxText, VerticalOverflow};
    use crate::props::{LineSpacing, ParaProps, RunProps};
    use f_office_units::Edges;

    let pt = |tenths: i64| Length::from_units(tenths * Length::UNITS_PER_POINT / 10);
    let line_of = |text: &str| {
        Block::Paragraph(Paragraph {
            props: std::rc::Rc::new(ParaProps {
                before: Some(Length::ZERO),
                after: Some(Length::ZERO),
                line: Some(LineSpacing::Auto(240)),
                ..ParaProps::default()
            }),
            runs: vec![Run::new(
                RunProps {
                    size: Some(20),
                    ..RunProps::default()
                },
                vec![Content::Text(text.to_owned())],
            )],
            ..Paragraph::empty()
        })
    };
    let (styles, settings) = (Styles::default(), Settings::default());
    let (theme, fonts) = (Theme::default(), FontTable::default());
    let context = base_context(&styles, &settings);
    let stories = context.for_stories();
    let sections = Sections::one(SectionLayout::plain(&Section::default(), 0));
    let mut layout = Layout::new(
        (&context, &stories),
        &sections,
        Shaper::new(&Fake, &theme, &fonts, &ShaperSettings::base()),
    );
    let shape = Floating {
        width: pt(1_000),
        height: pt(height_tenths),
        blocks: vec![line_of("alpha"), line_of("beta"), line_of("gamma")],
        insets: Edges {
            left: pt(72),
            top: pt(36),
            right: pt(72),
            bottom: pt(36),
        },
        anchor,
        vertical_overflow: VerticalOverflow::Clipped,
        box_text: BoxText::SmartArt,
        ..Floating::default()
    };
    let items = layout.draw_sized((&shape, Size::of(&shape)), pt(500), pt(300));
    (items, layout.output.placed)
}

#[test]
fn clipped_chart_shape_anchors_only_the_kept_lines() {
    use crate::floating::TextAnchor;

    let pt = |tenths: i64| Length::from_units(tenths * Length::UNITS_PER_POINT / 10);
    // Fake font at 10 pt is 10 pt high per line. A 22 pt box with 3.6 pt top and bottom insets
    // has 14.8 pt of inner height: only the first line ("alpha") fits, and middle/bottom
    // anchoring places that single kept line inside the 14.8 pt band (shift +2.4 pt / +4.8 pt).
    let (_, top_lines) = draw_clipped_chart_box(220, TextAnchor::Top);
    let (_, mid_lines) = draw_clipped_chart_box(220, TextAnchor::Center);
    let (_, bot_lines) = draw_clipped_chart_box(220, TextAnchor::Bottom);
    let texts: Vec<Vec<&str>> = [&top_lines, &mid_lines, &bot_lines]
        .into_iter()
        .map(|lines| lines.iter().map(|l| l.text.text.as_str()).collect())
        .collect();
    assert_eq!(texts, vec![vec!["alpha"], vec!["alpha"], vec!["alpha"]]);
    assert_eq!(mid_lines[0].top - top_lines[0].top, pt(24));
    assert_eq!(bot_lines[0].top - top_lines[0].top, pt(48));
}

#[test]
fn clipped_chart_shape_keeps_and_clips_overflowing_first_line() {
    use crate::floating::TextAnchor;
    use f_office_paint::{GroupClip, Item};

    let pt = |tenths: i64| Length::from_units(tenths * Length::UNITS_PER_POINT / 10);
    // A 10 pt box has 2.8 pt of inner height (shorter than one 10 pt line): line 1 is still
    // kept and its painted glyphs are clipped vertically to the shape's outer box [30 pt, 40 pt].
    let (short_items, short_lines) = draw_clipped_chart_box(100, TextAnchor::Top);
    assert_eq!(short_lines.len(), 1);
    assert_eq!(short_lines[0].text.text, "alpha");
    let clip = short_items.iter().find_map(|item| match item {
        Item::Group(group) => group.clip.as_ref(),
        _ => None,
    });
    let expected_clip = GroupClip::rect(Length::ZERO, pt(300), Section::default().width, pt(100));
    assert_eq!(clip, Some(&expected_clip));
}

#[test]
fn paints_shape_picture_fill_between_solid_fill_and_stroke() {
    use f_office_drawingml::shape::{Geometry, ShapeLook};
    use f_office_paint::{Image, Item, Rgb};
    use f_office_units::Edges;

    let pt = |n: i64| Length::from_units(n * Length::UNITS_PER_POINT);
    let mut pic = crate::picture::Picture::new(
        "document",
        "rId1",
        Edges::sized(pt(120), pt(60)),
        Edges::default(),
    );
    pic.image = Some(Image::new(vec![0xFF, 0xD8, 0xFF]));
    let shape = Floating {
        width: pt(120),
        height: pt(60),
        look: Some(ShapeLook::plain(
            Geometry::Rect,
            Some(Rgb::WHITE),
            Some((Rgb { r: 204, g: 0, b: 0 }, pt(6))),
        )),
        picture: Some(pic),
        ..Floating::default()
    };
    let (styles, settings) = (Styles::default(), Settings::default());
    let (theme, fonts) = (Theme::default(), FontTable::default());
    let context = base_context(&styles, &settings);
    let stories = context.for_stories();
    let sections = Sections::one(SectionLayout::plain(&Section::default(), 0));
    let mut layout = Layout::new(
        (&context, &stories),
        &sections,
        Shaper::new(&Fake, &theme, &fonts, &ShaperSettings::base()),
    );
    let items = layout.draw_sized((&shape, Size::of(&shape)), pt(108), pt(108));
    let kinds: Vec<&str> = items
        .iter()
        .map(|item| match item {
            Item::Path(path) if path.color == Rgb::WHITE => "fill",
            Item::Image(_) => "image",
            Item::Path(path) if path.color == (Rgb { r: 204, g: 0, b: 0 }) => "stroke",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, vec!["fill", "image", "stroke"]);
}

/// An earlier pass seen from a later page, as a reflow from that page's checkpoint sees it,
/// gives the note heights of the pages from there on as pages 0, 1 and on, and no wraps; a page
/// that a wrap names at or after the first page refuses the view, and a view from page 0 is the
/// pass itself.
#[test]
fn an_earlier_pass_seen_from_a_page_counts_the_pages_from_there() {
    use crate::layout::{CheckpointDisabled, EarlierPass, HeldPages, PageWraps};
    let heights: Vec<Length> = (1..=4)
        .map(|points| Length::from_points(points).unwrap())
        .collect();
    let wraps = PageWraps {
        held: HeldPages {
            bands: vec![1],
            squares: Vec::new(),
        },
        ..PageWraps::default()
    };
    let pass = EarlierPass {
        note_heights: super::NoteHeights(heights.clone()),
        wraps,
        ..EarlierPass::default()
    };
    assert_eq!(pass.wraps.end_page(), 2);
    let seen = pass.seen_from_page(2).unwrap();
    assert_eq!(seen.note_heights, super::NoteHeights(heights[2..].to_vec()));
    assert!(seen.wraps.is_empty() && seen.wraps.end_page() == 0);
    for first in [1, 2] {
        let expected = (first < 2).then_some(CheckpointDisabled::WRAPS);
        assert_eq!(pass.seen_from_page(first).err(), expected, "page {first}");
    }
    assert_eq!(pass.seen_from_page(0).unwrap().wraps.end_page(), 2);
}
