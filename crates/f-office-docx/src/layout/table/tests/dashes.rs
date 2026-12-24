//! The dashes of a table's lines of a dash style (quirk `BorderDashes`).

use crate::layout::testing::{filler, on_base_with, p, pass_with, rects, table};
use crate::numbering::Numbering;
use crate::quirks::{BorderDashes, ClosingDashStart, PagePartJunctions, SmallGapBorders};

/// The filled rectangles of the first page, in dots, of a table of one row of two cells with
/// lines of `style`, 1 pt wide, on its six sides, on a device that draws dashes as `dashes`
/// says.
fn lines(style: &str, dashes: BorderDashes) -> Vec<(i64, i64, i64, i64)> {
    lines_under(style, dashes, SmallGapBorders::DrawsSolid)
}

/// The rectangles of [`lines`] on a device that draws the lines of `dashSmallGap` as `gap` says.
fn lines_under(
    style: &str,
    dashes: BorderDashes,
    gap: SmallGapBorders,
) -> Vec<(i64, i64, i64, i64)> {
    let side = |name: &str| format!(r#"<w:{name} w:val="{style}" w:sz="8"/>"#);
    let borders = format!(
        "<w:tblBorders>{}</w:tblBorders>",
        ["top", "left", "bottom", "right", "insideH", "insideV"]
            .map(side)
            .concat()
    );
    let body = table(&borders, &[2880, 2880], &[("", &[&p("a"), &p("b")])]) + &p("c");
    let target = on_base_with(|p| p.with_variant(dashes).with_variant(gap));
    let list = pass_with(&body, ("", None), None, Numbering::default(), target).list;
    rects(&list, 0)
}

#[test]
fn draws_a_dash_style_solid_where_the_target_draws_no_dashes() {
    assert_eq!(
        lines("dotted", BorderDashes::DrawsSolid),
        lines("single", BorderDashes::DrawsSolid)
    );
}

#[test]
fn draws_a_solid_style_alike_on_both_variants() {
    assert_eq!(
        lines("single", BorderDashes::DashesCellPieces),
        lines("single", BorderDashes::DrawsSolid)
    );
}

/// A rectangle in dots: left, top, width and height.
type Box = (i64, i64, i64, i64);

/// Whether `inner` lies inside `outer`.
fn inside((x, y, w, h): Box, (ox, oy, ow, oh): Box) -> bool {
    x >= ox && y >= oy && x + w <= ox + ow && y + h <= oy + oh
}

/// The width across of the table's lines, the narrowest side of its solid rectangles.
fn thickness(solid: &[Box]) -> i64 {
    solid.iter().map(|&(_, _, w, h)| w.min(h)).min().unwrap()
}

#[test]
fn draws_each_dot_inside_a_solid_piece_and_no_longer_than_the_line_is_wide() {
    let solid = lines("single", BorderDashes::DrawsSolid);
    let dotted = lines("dotted", BorderDashes::DashesCellPieces);
    assert!(dotted.len() > solid.len() * 10);
    let thick = thickness(&solid);
    assert!(dotted.iter().all(|&(_, _, w, h)| w <= thick && h <= thick));
    assert!(
        dotted
            .iter()
            .all(|&dot| solid.iter().any(|&piece| inside(dot, piece)))
    );
}

#[test]
fn starts_each_piece_of_the_top_line_with_a_dot_at_its_left_end() {
    let solid = lines("single", BorderDashes::DrawsSolid);
    let dotted = lines("dotted", BorderDashes::DashesCellPieces);
    let thick = thickness(&solid);
    let top = solid.iter().map(|&(_, y, _, _)| y).min().unwrap();
    let mut on_top: Vec<Box> = dotted
        .into_iter()
        .filter(|&(_, y, _, _)| y == top)
        .collect();
    on_top.sort_unstable();
    // The pieces between the junctions, without the squares.
    let starts: Vec<i64> = solid
        .iter()
        .filter(|&&(_, y, w, h)| y == top && w > h)
        .map(|&(x, ..)| x)
        .collect();
    assert_eq!(starts.len(), 2);
    for left in starts {
        let first = on_top.iter().position(|&(x, ..)| x == left).unwrap();
        // The dot is one width long, and the next one starts two widths further right.
        assert_eq!(on_top[first].2, thick);
        assert_eq!(on_top[first + 1].0, left + 2 * thick);
    }
}

/// The limits that the warnings of `pass` name, with their counts.
fn limits(pass: &crate::layout::Pass) -> Vec<(crate::warnings::Limit, u32)> {
    pass.warnings
        .iter()
        .filter_map(|(warning, count)| match warning {
            crate::Warning::LimitReached { limit, .. } => Some((*limit, count)),
            _ => None,
        })
        .collect()
}

#[test]
fn draws_a_dashed_line_whole_where_its_dashes_would_pass_the_limit_of_its_page() {
    use crate::params::MAX_DASHED_PAGE_ITEMS;
    use crate::warnings::Limit;
    // A grid column of 50,000,000 twips, about 2.5 million points: each of its dotted lines,
    // 1 pt wide, would give more than a million dots.
    let side = |name: &str| format!(r#"<w:{name} w:val="dotted" w:sz="8"/>"#);
    let borders = format!(
        "<w:tblBorders>{}{}</w:tblBorders>",
        side("top"),
        side("bottom")
    );
    let body = table(&borders, &[50_000_000], &[("", &[&p("a")])]) + &p("c");
    let target = on_base_with(|p| p.with_variant(BorderDashes::DashesCellPieces));
    let pass = pass_with(&body, ("", None), None, Numbering::default(), target);
    assert!(rects(&pass.list, 0).len() <= MAX_DASHED_PAGE_ITEMS);
    let reached = limits(&pass);
    assert!(!reached.is_empty(), "{reached:?}");
    assert!(
        reached
            .iter()
            .all(|(limit, _)| *limit == Limit::DashedItems)
    );
    // The same table of an ordinary width keeps its dashes, without the warning.
    let body = table(&borders, &[2880], &[("", &[&p("a")])]) + &p("c");
    let target = on_base_with(|p| p.with_variant(BorderDashes::DashesCellPieces));
    let pass = pass_with(&body, ("", None), None, Numbering::default(), target);
    assert_eq!(limits(&pass), Vec::new());
}

/// The dots of the top line of a table of one row of two cells, 2,880 and 2,900 twips wide,
/// with dotted lines 1 pt wide above and below its cells and none down at its sides or between
/// them, on a device that draws dashes as `dashes` says, in dots from the left, with the top
/// line's width.
fn top_dots_without_lines_down(dashes: BorderDashes) -> (Vec<i64>, i64) {
    let side = |name: &str, style: &str| format!(r#"<w:{name} w:val="{style}" w:sz="8"/>"#);
    let borders = format!(
        "<w:tblBorders>{}{}{}{}{}</w:tblBorders>",
        side("top", "dotted"),
        side("bottom", "dotted"),
        side("left", "none"),
        side("right", "none"),
        side("insideV", "none")
    );
    let body = table(&borders, &[2880, 2900], &[("", &[&p("a"), &p("b")])]) + &p("c");
    let target = on_base_with(|p| p.with_variant(dashes));
    let list = pass_with(&body, ("", None), None, Numbering::default(), target).list;
    let lines = rects(&list, 0);
    let top = lines.iter().map(|&(_, y, _, _)| y).min().unwrap();
    let mut on_top: Vec<Box> = lines.into_iter().filter(|&(_, y, _, _)| y == top).collect();
    on_top.sort_unstable();
    let thick = on_top.iter().map(|&(_, _, _, h)| h).min().unwrap();
    (on_top.into_iter().map(|(x, ..)| x).collect(), thick)
}

#[test]
fn starts_the_dots_again_in_each_cell_where_no_line_down_divides_the_line() {
    let (dots, thick) = top_dots_without_lines_down(BorderDashes::DashesCellPieces);
    // The dots run two widths apart in each cell. At the pass from the first cell to the
    // second, the room of one width at the second cell's start holds a square, and the second
    // cell's dots start right after it, one width on: the only step of one width, and the
    // steps into and out of the square are the only ones of another length than two widths.
    let breaks: Vec<usize> = (1..dots.len())
        .filter(|&i| dots[i] - dots[i - 1] != 2 * thick)
        .collect();
    let rooms: Vec<usize> = (1..dots.len())
        .filter(|&i| dots[i] - dots[i - 1] == thick)
        .collect();
    assert_eq!(rooms.len(), 1, "{dots:?}");
    let room = rooms[0];
    assert!(room > 2 && room < dots.len() - 1, "{dots:?}");
    assert!(
        breaks.iter().all(|&i| i == room || i + 1 == room),
        "{dots:?}"
    );
}

/// The dots of a line, each as its left end and its width in dots.
type Dots = Vec<(i64, i64)>;

/// The rows of the table of [`top_and_bottom_dots`].
#[derive(Clone, Copy)]
enum Closed {
    /// One row of two cells from left to right.
    Plain,
    /// One row of two cells from right to left (`w:bidiVisual`).
    RightToLeft,
    /// Two rows, whose first cell is merged down (`w:vMerge`) into the last.
    MergedDown,
    /// Two rows of an exact height of 300 pt below lines of text, which break between pages.
    Broken,
    /// The rows of [`Closed::Broken`], whose first cell is merged down across the break.
    BrokenMerged,
}

/// The table of [`top_and_bottom_dots`] with the table properties `props`, as `closed` says.
fn closed_table(props: &str, closed: Closed) -> String {
    let widths = [2880, 2900];
    match closed {
        Closed::Plain => table(props, &widths, &[("", &[&p("a"), &p("b")])]),
        Closed::RightToLeft => {
            let props = format!("<w:bidiVisual/>{props}");
            table(&props, &widths, &[("", &[&p("a"), &p("b")])])
        }
        Closed::Broken => {
            let tall = r#"<w:trHeight w:val="6000" w:hRule="exact"/>"#;
            let rows: [(&str, &[&str]); 2] =
                [(tall, &[&p("a"), &p("b")]), (tall, &[&p("c"), &p("d")])];
            filler(10) + &table(props, &widths, &rows)
        }
        Closed::BrokenMerged => {
            let tall = r#"<w:trHeight w:val="6000" w:hRule="exact"/>"#;
            let restart = format!(r#"<w:tcPr><w:vMerge w:val="restart"/></w:tcPr>{}"#, p("a"));
            let goes_on = format!("<w:tcPr><w:vMerge/></w:tcPr>{}", p(""));
            let rows: [(&str, &[&str]); 2] =
                [(tall, &[&restart, &p("b")]), (tall, &[&goes_on, &p("d")])];
            filler(10) + &table(props, &widths, &rows)
        }
        Closed::MergedDown => {
            let restart = format!(r#"<w:tcPr><w:vMerge w:val="restart"/></w:tcPr>{}"#, p("a"));
            let goes_on = format!("<w:tcPr><w:vMerge/></w:tcPr>{}", p(""));
            let rows: [(&str, &[&str]); 2] =
                [("", &[&restart, &p("b")]), ("", &[&goes_on, &p("d")])];
            table(props, &widths, &rows)
        }
    }
}

/// The dots of the top and of the bottom line of a table of two cells, `closed`, with dotted
/// lines, 1 pt wide, above and below it and none at its sides or between its cells, on a device
/// that draws dashes, cuts the lines at a page's foot at their junctions and starts the pieces
/// of a line that closes a table or its part as `start` says, each as its left end and its
/// width in dots, from the left, on the first page.
fn top_and_bottom_dots(start: ClosingDashStart, closed: Closed) -> (Dots, Dots) {
    let side = |name: &str, style: &str| format!(r#"<w:{name} w:val="{style}" w:sz="8"/>"#);
    let borders = format!(
        "<w:tblBorders>{}{}{}{}{}</w:tblBorders>",
        side("top", "dotted"),
        side("bottom", "dotted"),
        side("left", "none"),
        side("right", "none"),
        side("insideV", "none")
    );
    let body = closed_table(&borders, closed) + &p("c");
    let target = on_base_with(|p| {
        p.with_variant(BorderDashes::DashesCellPieces)
            .with_variant(start)
            .with_variant(PagePartJunctions::Cut)
    });
    let list = pass_with(&body, ("", None), None, Numbering::default(), target).list;
    let lines = rects(&list, 0);
    let top = lines.iter().map(|&(_, y, _, _)| y).min().unwrap();
    let bottom = lines.iter().map(|&(_, y, _, _)| y).max().unwrap();
    let on = |row: i64| {
        let mut dots: Dots = lines
            .iter()
            .filter(|&&(_, y, _, _)| y == row)
            .map(|&(x, _, w, _)| (x, w))
            .collect();
        dots.sort_unstable();
        dots
    };
    (on(top), on(bottom))
}

/// The left end of the square at the pass of a line's `dots`: the dot before the only step of
/// one width `thick`, as the dots of the next cell start at the square's end.
fn square_at_pass(dots: &[(i64, i64)], thick: i64) -> i64 {
    let after: Vec<usize> = (1..dots.len())
        .filter(|&i| dots[i].0 - dots[i - 1].0 == thick)
        .collect();
    assert_eq!(after.len(), 1, "{dots:?}");
    dots[after[0] - 1].0
}

#[test]
fn starts_the_dots_of_a_line_that_closes_a_table_further_left_where_the_target_does() {
    let (top, bottom) = top_and_bottom_dots(ClosingDashStart::AtLine, Closed::Plain);
    assert_eq!(top, bottom);
    // The bottom line's first dot and its square at the pass lie the lead of 0.72 pt left of
    // the top line's, and its first piece still ends at the pass, where the top line's square
    // starts: its last dot is cut there.
    let (top, bottom) = top_and_bottom_dots(ClosingDashStart::Early, Closed::Plain);
    let lead = crate::params::CLOSING_DASH_LEAD.units() / crate::grid::DOT;
    let thick = top.iter().map(|&(_, w)| w).max().unwrap();
    let pass = square_at_pass(&top, thick);
    assert_eq!(bottom[0].0, top[0].0 - lead, "{top:?} {bottom:?}");
    assert_eq!(square_at_pass(&bottom, thick), pass - lead);
    assert!(
        bottom.iter().any(|&(x, w)| x + w == pass && w < thick),
        "{bottom:?}"
    );
}

#[test]
fn starts_a_solid_line_that_closes_a_table_further_left_where_the_target_does() {
    // A table with only a top and a bottom line, as a three-line table has.
    let props = r#"<w:tblBorders><w:top w:val="single" w:sz="12"/><w:bottom w:val="single" w:sz="12"/></w:tblBorders>"#;
    let body = closed_table(props, Closed::Plain) + &p("c");
    let ends = |start: ClosingDashStart| {
        let target = on_base_with(|p| p.with_variant(start));
        let list = pass_with(&body, ("", None), None, Numbering::default(), target).list;
        let mut lines = rects(&list, 0);
        lines.sort_unstable_by_key(|&(x, y, _, _)| (y, x));
        let left = |line: Option<&(i64, i64, i64, i64)>| line.map(|&(x, _, _, _)| x).unwrap();
        let foot = lines.last().map(|&(_, y, _, _)| y);
        let bottom = lines.iter().find(|&&(_, y, _, _)| Some(y) == foot);
        (left(lines.first()), left(bottom))
    };
    let (top, bottom) = ends(ClosingDashStart::AtLine);
    assert_eq!(top, bottom);
    let (top, bottom) = ends(ClosingDashStart::Early);
    let lead = crate::params::CLOSING_DASH_LEAD.units() / crate::grid::DOT;
    assert_eq!(bottom, top - lead);
}

#[test]
fn starts_the_line_that_closes_a_table_in_place_below_a_merge_or_from_right_to_left() {
    for closed in [Closed::RightToLeft, Closed::MergedDown] {
        let (top, bottom) = top_and_bottom_dots(ClosingDashStart::Early, closed);
        assert_eq!(top, bottom);
    }
}

#[test]
fn starts_a_page_foot_line_in_place_above_a_merge_that_goes_on_below_it() {
    // The line below the first row at the first page's foot starts early, as a table's last
    // line does, but in place when the first cell's merged region goes on to the next page.
    let lead = crate::params::CLOSING_DASH_LEAD.units() / crate::grid::DOT;
    let (top, bottom) = top_and_bottom_dots(ClosingDashStart::Early, Closed::Broken);
    assert_eq!(bottom[0].0, top[0].0 - lead, "{top:?} {bottom:?}");
    let (top, bottom) = top_and_bottom_dots(ClosingDashStart::Early, Closed::BrokenMerged);
    assert_eq!(top, bottom);
}

#[test]
fn draws_a_small_gap_line_solid_where_the_target_draws_that_style_solid() {
    assert_eq!(
        lines_under(
            "dashSmallGap",
            BorderDashes::DashesCellPieces,
            SmallGapBorders::DrawsSolid
        ),
        lines("single", BorderDashes::DashesCellPieces)
    );
}

#[test]
fn lays_the_dashes_of_a_small_gap_line_from_the_page_edge() {
    let solid = lines("single", BorderDashes::DrawsSolid);
    let dashed = lines_under(
        "dashSmallGap",
        BorderDashes::DashesCellPieces,
        SmallGapBorders::PageDashes,
    );
    assert!(dashed.len() > solid.len() * 5);
    assert!(
        dashed
            .iter()
            .all(|&dash| solid.iter().any(|&piece| inside(dash, piece)))
    );
    // Each dash across, other than the junction squares, lies in a dash of four widths that
    // starts a whole number of repeats of five widths from the page's left edge.
    let thick = thickness(&solid);
    let across = dashed
        .iter()
        .filter(|&&(_, _, w, h)| h == thick && w != thick);
    for &(x, _, w, _) in across {
        let phase = x.rem_euclid(5 * thick);
        assert!(phase + w <= 4 * thick, "{x} {w} {thick}");
    }
}
