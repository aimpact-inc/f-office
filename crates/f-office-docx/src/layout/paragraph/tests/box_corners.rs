//! The side lines of a paragraph's box and the corners where they meet its top and bottom
//! lines, as a target draws them (`BoxCorners`).

use std::collections::BTreeSet;

use crate::grid::DOT;
use crate::layout::testing::{NORMAL, drawn_items, on_base_with, pass_with, rects, table};
use crate::numbering::Numbering;
use crate::quirks::{
    BorderTextEdge, BottomBorderParts, BoxCorners, ParagraphBorderDashes, ShadowedBorderSides,
    ThreeDBorders,
};
use f_office_paint::{DisplayList, Item};

/// A rectangle of a page in device dots: x, y, width and height, as `rects` gives it.
type Rect = (i64, i64, i64, i64);

/// A rectangle of a page in layout units, x, y, width and height, with its red, green and blue.
type Painted = (i64, i64, i64, i64, (u8, u8, u8));

/// The display list of a paragraph of one line with the sides `sides` (the children of
/// `w:pBdr`), laid out for the base target under `rule`, with the top and bottom lines' lines and
/// gaps stacked from the rounded text edge and 3-D sides drawn as three bands.
fn boxed_list(sides: &str, rule: BoxCorners) -> DisplayList {
    let body = format!("<w:p><w:pPr><w:pBdr>{sides}</w:pBdr></w:pPr><w:r><w:t>a</w:t></w:r></w:p>");
    let target = on_base_with(|profile| {
        profile
            .with_variant(rule)
            .with_variant(BorderTextEdge::Rounded)
            .with_variant(BottomBorderParts::Stacked)
            .with_variant(ThreeDBorders::Bands)
    });
    pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list
}

/// The rectangles of the first page of a paragraph of one line with the sides `sides`, laid
/// out as [`boxed_list`] lays it out under `BoxCorners::Nested`, with the lines of dash styles
/// drawn as their dashes, in the order of drawing.
fn dashed(sides: &str) -> Vec<Rect> {
    let body = format!("<w:p><w:pPr><w:pBdr>{sides}</w:pBdr></w:pPr><w:r><w:t>a</w:t></w:r></w:p>");
    let target = on_base_with(|profile| {
        profile
            .with_variant(BoxCorners::Nested)
            .with_variant(BorderTextEdge::Rounded)
            .with_variant(BottomBorderParts::Stacked)
            .with_variant(ThreeDBorders::Bands)
            .with_variant(ParagraphBorderDashes::BoxPieces)
    });
    rects(
        &pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list,
        0,
    )
}

/// The rectangles of the first page of [`boxed_list`], sorted.
fn boxed(sides: &str, rule: BoxCorners) -> Vec<Rect> {
    let mut drawn = rects(&boxed_list(sides, rule), 0);
    drawn.sort_unstable();
    drawn
}

/// The rectangles of the first page of `list` with their colors, in the order of drawing.
fn painted(list: &DisplayList) -> Vec<Painted> {
    drawn_items(&list.pages()[0])
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) => Some((
                r.x.units(),
                r.y.units(),
                r.width.units(),
                r.height.units(),
                (r.color.r, r.color.g, r.color.b),
            )),
            _ => None,
        })
        .collect()
}

/// The side `name` of `style`, `size` eighths of a point wide, 4 pt from the text.
fn side(name: &str, style: &str, size: u32) -> String {
    format!(r#"<w:{name} w:val="{style}" w:sz="{size}" w:space="4"/>"#)
}

/// A box whose top and bottom take `across` and whose left and right take `down`, each a style
/// and a width.
fn box_of(across: (&str, u32), down: (&str, u32)) -> String {
    [
        side("top", across.0, across.1),
        side("left", down.0, down.1),
        side("bottom", across.0, across.1),
        side("right", down.0, down.1),
    ]
    .concat()
}

/// The lines of the box's top and bottom, the rectangles wider than 100 dots, from the top, and
/// the rectangles left of them, the left side's lines and corner pieces.
fn parts(drawn: &[Rect]) -> (Vec<Rect>, Vec<Rect>) {
    let mut across: Vec<Rect> = drawn.iter().copied().filter(|r| r.2 > 100).collect();
    across.sort_unstable_by_key(|r| r.1);
    let inner_left = across.first().map_or(0, |r| r.0);
    let left = drawn.iter().copied().filter(|r| r.0 < inner_left).collect();
    (across, left)
}

/// The side lines of `drawn`, the rectangles taller than 20 dots and narrower than 20, from the
/// left.
fn side_lines(drawn: &[Rect]) -> Vec<Rect> {
    let mut lines: Vec<Rect> = drawn
        .iter()
        .copied()
        .filter(|r| r.3 > 20 && r.2 < 20)
        .collect();
    lines.sort_unstable();
    lines
}

#[test]
fn nests_the_lines_of_a_double_box_at_its_corners_where_the_target_does() {
    // Double lines of 1.5 pt: each line and gap 6.25 dots, rounded down to 6.
    let sides = box_of(("double", 12), ("double", 12));
    let (across, left) = parts(&boxed(&sides, BoxCorners::Nested));
    let [top_outer, top_inner, bottom_inner, bottom_outer] = across[..] else {
        panic!("four lines across: {across:?}");
    };
    let inner_left = top_outer.0;
    let (top_edge, bottom_edge) = (top_inner.1 + top_inner.3, bottom_inner.1);
    let [outer, inner] = side_lines(&left)[..] else {
        panic!("two side lines: {left:?}");
    };
    // The side's lines and gap stack out from its inner edge, 6 dots each, and both side lines
    // run from the top band's inner edge to the bottom band's.
    assert_eq!((inner.0 + inner.2, inner.2), (inner_left, 6));
    assert_eq!((outer.0 + outer.2 + 6, outer.2), (inner.0, 6));
    for line in [outer, inner] {
        assert_eq!((line.1, line.1 + line.3), (top_edge, bottom_edge));
    }
    // At each corner, per depth from the outer edge in: the side's line from the outer edge of
    // the top's or the bottom's line of its depth to that band's inner edge, and that line from
    // the outer edge of the side's line of its depth to the side's inner edge.
    let pieces = [
        (outer.0, top_outer.1, 6, top_edge - top_outer.1),
        (outer.0, top_outer.1, inner_left - outer.0, 6),
        (inner.0, top_inner.1, 6, 6),
        (inner.0, top_inner.1, inner_left - inner.0, 6),
        (outer.0, bottom_edge, 6, bottom_outer.1 + 6 - bottom_edge),
        (outer.0, bottom_outer.1, inner_left - outer.0, 6),
        (inner.0, bottom_inner.1, 6, 6),
        (inner.0, bottom_inner.1, inner_left - inner.0, 6),
    ];
    assert!(
        pieces.iter().all(|piece| left.contains(piece)),
        "{pieces:?} in {left:?}"
    );
    assert_eq!(left.len(), pieces.len() + 2, "{left:?}");
}

#[test]
fn runs_the_side_lines_of_a_double_box_through_its_corners_where_the_target_does() {
    // Under `Crossed` the side lines run through the corners, and the top and bottom lines end
    // at the side's inner edge: no piece of a line turns a corner.
    let sides = box_of(("double", 12), ("double", 12));
    let (_, crossed) = parts(&boxed(&sides, BoxCorners::Crossed));
    assert!(crossed.iter().all(|r| r.3 > 6), "{crossed:?}");
}

#[test]
fn runs_double_top_and_bottom_lines_over_single_side_lines_where_the_target_does() {
    let sides = box_of(("double", 12), ("single", 8));
    let drawn = boxed(&sides, BoxCorners::Nested);
    let mut across: Vec<Rect> = drawn.iter().copied().filter(|r| r.2 > 100).collect();
    across.sort_unstable_by_key(|r| r.1);
    let [_, top_inner, bottom_inner, _] = across[..] else {
        panic!("four lines across: {across:?}");
    };
    let [left, right] = side_lines(&drawn)[..] else {
        panic!("two side lines: {drawn:?}");
    };
    // The single lines of 1 pt are 4 dots wide and run between the inner edges of the top's and
    // the bottom's innermost lines.
    assert_eq!((left.2, right.2), (4, 4));
    for line in [left, right] {
        assert_eq!((line.1, line.1 + line.3), (top_inner.1 + 6, bottom_inner.1));
    }
    // Every line of the top and the bottom runs from the left side's outer edge to the right
    // side's inner edge as one rectangle, and on over the right side as a piece of its own.
    for line in &across {
        assert_eq!((line.0, line.0 + line.2), (left.0, right.0), "{drawn:?}");
        let piece = (right.0, line.1, 4, line.3);
        assert!(drawn.contains(&piece), "{piece:?} in {drawn:?}");
    }
    assert_eq!(drawn.len(), 2 * across.len() + 2, "{drawn:?}");
}

#[test]
fn ends_single_side_lines_at_the_outer_edge_of_the_bottom_line_where_the_target_does() {
    // The start and the end of the left side's pieces against the top line's top and the
    // bottom line's bottom, for single lines of each width.
    let ends = |size: u32, rule: BoxCorners| {
        let sides = box_of(("single", size), ("single", size));
        let (across, left) = parts(&boxed(&sides, rule));
        let (top, bottom) = (across[0], across[across.len() - 1]);
        let start = left.iter().map(|r| r.1).min();
        let end = left.iter().map(|r| r.1 + r.3).max();
        ((start, end), (Some(top.1), Some(bottom.1 + bottom.3)))
    };
    let sizes = [2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 24, 28, 36, 40, 48];
    for size in sizes {
        let (line, box_edges) = ends(size, BoxCorners::Nested);
        assert_eq!(line, box_edges, "w:sz {size}");
    }
    // Under `Crossed` some side lines end below the bottom line, at the paragraph's end.
    assert!(
        sizes.iter().any(|&size| {
            let (line, box_edges) = ends(size, BoxCorners::Crossed);
            line != box_edges
        }),
        "every side line ends at the bottom line under Crossed"
    );
}

#[test]
fn draws_the_top_line_over_a_single_side_of_another_color_where_the_target_does() {
    // Single lines of 3 pt: a red top, blue sides and a green bottom.
    let side = |name: &str, color: &str| {
        format!(r#"<w:{name} w:val="single" w:sz="24" w:space="4" w:color="{color}"/>"#)
    };
    let sides = [
        side("top", "FF0000"),
        side("left", "0000FF"),
        side("bottom", "00A000"),
        side("right", "0000FF"),
    ]
    .concat();
    let (red, blue) = ((255, 0, 0), (0, 0, 255));
    // The color of the last rectangle painted over the top left corner square.
    let corner = |rule: BoxCorners| {
        let drawn = painted(&boxed_list(&sides, rule));
        let top = drawn
            .iter()
            .filter(|r| r.4 == red)
            .max_by_key(|r| r.2)
            .copied()
            .expect("a red top line");
        let left = drawn
            .iter()
            .filter(|r| r.4 == blue)
            .map(|r| r.0)
            .min()
            .expect("a blue side line");
        drawn
            .iter()
            .rev()
            .find(|r| r.0 <= left && left < r.0 + r.2 && r.1 <= top.1 && top.1 < r.1 + r.3)
            .map(|r| r.4)
    };
    assert_eq!(corner(BoxCorners::Nested), Some(red));
    assert_eq!(corner(BoxCorners::Crossed), Some(blue));
}

#[test]
fn draws_each_crossing_corner_square_twice_where_the_target_does() {
    // Single lines of 1 pt: the left side stops at the top line's bottom and starts again at the
    // bottom line's top, and each corner square is drawn twice, as the side's piece and as the
    // top's or the bottom's piece.
    let sides = box_of(("single", 8), ("single", 8));
    let (across, left) = parts(&boxed(&sides, BoxCorners::Nested));
    let (top, bottom) = (across[0], across[across.len() - 1]);
    let x = left[0].0;
    let square = |line: Rect| (x, line.1, left[0].2, line.3);
    let count = |rect: Rect| left.iter().filter(|r| **r == rect).count();
    assert_eq!(count(square(top)), 2, "{left:?}");
    assert_eq!(count(square(bottom)), 2, "{left:?}");
    let middle = (x, top.1 + top.3, left[0].2, bottom.1 - top.1 - top.3);
    assert_eq!(count(middle), 1, "{left:?}");
}

/// Asserts that the rectangles `pieces` of `drawn` lie in the rows of `line`.
fn assert_rows(drawn: &[Rect], line: Rect, pieces: [usize; 4]) {
    for at in pieces {
        assert_eq!((drawn[at].1, drawn[at].3), (line.1, line.3), "{drawn:?}");
    }
}

#[test]
fn draws_each_corner_with_its_line_and_the_side_lines_last_where_the_target_does() {
    // Single lines of 1 pt: the top line's left corner, the top line and its right corner, the
    // bottom line's alike, and then the side lines, between the lines' inner edges.
    let sides = box_of(("single", 8), ("single", 8));
    let drawn = rects(&boxed_list(&sides, BoxCorners::Nested), 0);
    assert_eq!(drawn.len(), 12, "{drawn:?}");
    let (top, bottom) = (drawn[2], drawn[7]);
    assert!(top.2 > 100 && bottom.2 > 100, "{drawn:?}");
    assert_rows(&drawn, top, [0, 1, 3, 4]);
    assert_rows(&drawn, bottom, [5, 6, 8, 9]);
    assert!(
        drawn[0].0 < top.0 && drawn[3].0 >= top.0 + top.2,
        "{drawn:?}"
    );
    for line in &drawn[10..] {
        assert_eq!((line.1, line.1 + line.3), (top.1 + top.3, bottom.1));
    }
}

#[test]
fn colors_the_corner_pieces_of_3d_boxes_where_the_target_does() {
    // 3-D lines of 3 pt, drawn as three bands in three shades: a `threeDEmboss` top and bottom
    // in `top` against sides of `style` in `color`. The colors of the first six pieces, the top
    // left corner's side and top pieces from the outer edge in, and of the top line's bands
    // after them, from its outer edge in.
    let corner_in = |top: &str, style: &str, color: &str| {
        let side = |name: &str, style: &str, color: &str| {
            format!(r#"<w:{name} w:val="{style}" w:sz="24" w:space="4" w:color="{color}"/>"#)
        };
        let sides = [
            side("top", "threeDEmboss", top),
            side("left", style, color),
            side("bottom", "threeDEmboss", top),
            side("right", style, color),
        ]
        .concat();
        let drawn = painted(&boxed_list(&sides, BoxCorners::Nested));
        let colors: Vec<(u8, u8, u8)> = drawn.iter().map(|r| r.4).collect();
        (colors[..6].to_vec(), colors[6..9].to_vec())
    };
    let corner = |style: &str, color: &str| corner_in("FF0000", style, color);
    // Sides that draw alike: each piece takes its line's shade, the side's as the top's.
    let (pieces, line) = corner("threeDEmboss", "FF0000");
    assert_eq!(line.iter().collect::<BTreeSet<_>>().len(), 3, "{line:?}");
    let shades = [line[0], line[0], line[1], line[1], line[2], line[2]];
    assert_eq!(pieces, shades);
    // Sides of the opposite relief in the same color: the side's pieces take the top's shades.
    assert_eq!(corner("threeDEngrave", "FF0000").0, shades);
    // Sides in another color: each piece takes its border's own color.
    let (red, blue) = ((255, 0, 0), (0, 0, 255));
    assert_eq!(
        corner("threeDEngrave", "0000FF").0,
        [blue, red, blue, red, blue, red]
    );
    // The automatic color differs from black as written: each piece takes the plain black.
    let (pieces, line) = corner_in("auto", "threeDEmboss", "000000");
    assert_eq!(line.iter().collect::<BTreeSet<_>>().len(), 3, "{line:?}");
    assert_eq!(pieces, [(0, 0, 0); 6]);
}

#[test]
fn runs_a_3d_line_over_a_3d_side_of_another_width_where_the_target_does() {
    // A `threeDEmboss` top and bottom of 3 pt against `threeDEmboss` sides of 1.5 pt: the top
    // and the bottom line's bands run from the left side's outer edge to the right side's inner
    // edge, and over the right side as pieces of their own; the sides' bands start at the top's
    // inner edge.
    let sides = box_of(("threeDEmboss", 24), ("threeDEmboss", 12));
    let drawn = boxed(&sides, BoxCorners::Nested);
    let mut across: Vec<Rect> = drawn.iter().copied().filter(|r| r.2 > 100).collect();
    across.sort_unstable_by_key(|r| r.1);
    let lines = side_lines(&drawn);
    let (left, right) = (lines[0], lines[lines.len() - 1]);
    let top_edge = across[2].1 + across[2].3;
    for band in &across[..3] {
        assert_eq!(band.0, left.0, "{drawn:?}");
        assert!(
            drawn
                .iter()
                .any(|r| r.0 == band.0 + band.2 && r.1 == band.1 && r.3 == band.3)
        );
    }
    assert_eq!(lines.len(), 6, "{drawn:?}");
    assert!(lines.iter().all(|r| r.1 == top_edge), "{lines:?}");
    assert!(right.0 + right.2 > across[0].0 + across[0].2, "{drawn:?}");
}

#[test]
fn runs_a_single_top_line_over_a_single_side_of_another_width_where_the_target_does() {
    // A single top and bottom of 1.5 pt (6 dots) against single sides of 0.5 pt (2 dots): the
    // top and the bottom line run from the left side's outer edge, over the right side as a
    // piece of their own, and the sides run between them.
    let sides = box_of(("single", 12), ("single", 4));
    let drawn = boxed(&sides, BoxCorners::Nested);
    let mut across: Vec<Rect> = drawn.iter().copied().filter(|r| r.2 > 100).collect();
    across.sort_unstable_by_key(|r| r.1);
    let (top, bottom) = (across[0], across[across.len() - 1]);
    let [left, right] = side_lines(&drawn)[..] else {
        panic!("two side lines: {drawn:?}");
    };
    for line in [left, right] {
        assert_eq!(
            (line.1, line.1 + line.3),
            (top.1 + top.3, bottom.1),
            "{drawn:?}"
        );
    }
    for line in [top, bottom] {
        assert_eq!((line.0, line.0 + line.2), (left.0, right.0), "{drawn:?}");
        let piece = (right.0, line.1, right.2, line.3);
        assert!(drawn.contains(&piece), "{piece:?} in {drawn:?}");
    }
    assert_eq!(drawn.len(), 6, "{drawn:?}");
}

#[test]
fn draws_the_corner_squares_of_a_dotted_box_twice_with_its_lines_where_the_target_does() {
    // Dotted lines of 1.5 pt: each corner square comes twice before or after the top's or the
    // bottom's dots, and the side's dots start below the top line.
    let drawn = dashed(&box_of(("dotted", 12), ("dotted", 12)));
    let square = drawn[0];
    assert_eq!(square.2, square.3, "{drawn:?}");
    assert_eq!(drawn[1], square, "{drawn:?}");
    assert_eq!(
        drawn.iter().filter(|r| **r == square).count(),
        2,
        "{drawn:?}"
    );
    let top_dots: Vec<&Rect> = drawn[2..]
        .iter()
        .take_while(|r| r.1 == square.1 && r.0 > square.0)
        .collect();
    assert!(top_dots.len() > 10, "{drawn:?}");
    assert_eq!(top_dots[0].0, square.0 + square.2, "{drawn:?}");
    let side_first = drawn
        .iter()
        .filter(|r| r.0 == square.0 && **r != square)
        .map(|r| r.1)
        .min();
    assert_eq!(side_first, Some(square.1 + square.3), "{drawn:?}");
}

#[test]
fn dashes_a_line_over_a_wider_dotted_side_from_the_side_outer_edge_where_the_target_does() {
    // A dotted top and bottom of 1 pt over dotted sides of 2.5 pt: the top's dots start at the
    // left side's outer edge, two widths of the line apart, and a piece of dots runs over the
    // right side from its inner edge.
    let drawn = dashed(&box_of(("dotted", 8), ("dotted", 20)));
    let outer = drawn.iter().map(|r| r.0).min().unwrap_or_default();
    let top = drawn.iter().map(|r| r.1).min().unwrap_or_default();
    let width = drawn.iter().find(|r| r.1 == top).map_or(0, |r| r.3);
    let top_dots: Vec<&Rect> = drawn.iter().filter(|r| r.1 == top).collect();
    let bottom = drawn.iter().map(|r| r.1).max().unwrap_or_default();
    let right_side = drawn
        .iter()
        .filter(|r| r.1 > top + width && r.1 < bottom)
        .map(|r| r.0)
        .max()
        .unwrap_or_default();
    assert_eq!(top_dots.first().map(|r| r.0), Some(outer), "{drawn:?}");
    let (line, over): (Vec<&&Rect>, Vec<&&Rect>) = top_dots.iter().partition(|r| r.0 < right_side);
    assert!(line.len() > 10, "{drawn:?}");
    assert!(
        line.iter().all(|r| (r.0 - outer) % (2 * width) == 0),
        "{line:?}"
    );
    assert_eq!(over.first().map(|r| r.0), Some(right_side), "{drawn:?}");
}

#[test]
fn runs_a_single_line_over_dotted_sides_where_the_target_does() {
    // A single top and bottom of 1.5 pt over dotted sides of 1.5 pt: the top line is one
    // rectangle from the left side's outer edge, and the sides' dots start below it.
    let drawn = dashed(&box_of(("single", 12), ("dotted", 12)));
    let outer = drawn.iter().map(|r| r.0).min().unwrap_or_default();
    let top = drawn
        .iter()
        .copied()
        .filter(|r| r.2 > 100)
        .min_by_key(|r| r.1)
        .unwrap_or_default();
    assert_eq!(top.0, outer, "{drawn:?}");
    let side_first = drawn
        .iter()
        .filter(|r| r.0 == outer && r.1 > top.1)
        .map(|r| r.1)
        .min();
    assert_eq!(side_first, Some(top.1 + top.3), "{drawn:?}");
}

#[test]
fn draws_black_shadow_below_bottom_and_right_of_right_border() {
    let side = |name: &str| {
        format!(r#"<w:{name} w:val="single" w:sz="12" w:space="1" w:color="FF0000" w:shadow="1"/>"#)
    };
    let sides = [side("top"), side("left"), side("bottom"), side("right")].concat();
    let drawn = painted(&boxed_list(&sides, BoxCorners::Nested));
    let black = (0, 0, 0);
    let red = (255, 0, 0);
    let black_rects: Vec<_> = drawn.iter().filter(|r| r.4 == black).copied().collect();
    let red_rects: Vec<_> = drawn.iter().filter(|r| r.4 == red).copied().collect();
    assert!(!red_rects.is_empty(), "expected red border lines");
    // Bottom shadow + right shadow + bottom-right corner pieces (4 black rects).
    assert_eq!(black_rects.len(), 4, "{black_rects:?}");
    let bottom_red_end = red_rects.iter().map(|r| r.1 + r.3).max().unwrap();
    let right_red_end = red_rects.iter().map(|r| r.0 + r.2).max().unwrap();
    assert!(
        black_rects
            .iter()
            .any(|r| r.1 == bottom_red_end && r.2 > 100),
        "expected black shadow bar directly below bottom border: {black_rects:?}"
    );
    assert!(
        black_rects.iter().any(|r| r.0 == right_red_end && r.3 > 10),
        "expected black shadow bar directly right of right border: {black_rects:?}"
    );
}

/// The widths in dots of the red lines down of `drawn` from the left and of its red lines across
/// from the top, the rectangles of the color `C00000` longer than 15 dots and at most 20 wide.
fn red_line_widths(drawn: &[Painted]) -> (Vec<i64>, Vec<i64>) {
    let red = drawn.iter().filter(|r| r.4 == (0xC0, 0, 0));
    let dots = |units: i64| units / DOT;
    let (mut down, mut across) = (BTreeSet::new(), BTreeSet::new());
    for &(x, y, width, height, _) in red {
        if width < height && dots(height) > 60 {
            down.insert((x, dots(width)));
        } else if dots(width) > 100 {
            across.insert((y, dots(height)));
        }
    }
    let widths = |lines: BTreeSet<(i64, i64)>| lines.into_iter().map(|line| line.1).collect();
    (widths(down), widths(across))
}

#[test]
fn mirrors_the_lines_of_shadowed_bottom_and_right_sides_where_the_target_does() {
    // Word 16 for Windows: `thinThickSmallGap` of 2.25 pt, a line of 2.16 pt outside one of
    // 0.72 pt at the top and the left, 9 and 3 dots of the base target. Its bottom and right sides
    // repeat that order from the top and from the left, unless they have a shadow.
    let lines = |shadows: [bool; 4], rule: ShadowedBorderSides, direction: Option<&str>| {
        let sides = ["top", "left", "bottom", "right"]
            .iter()
            .zip(shadows)
            .map(|(name, shadow)| {
                let shadow = if shadow { r#" w:shadow="1""# } else { "" };
                format!(r#"<w:{name} w:val="thinThickSmallGap" w:sz="18" w:space="4" w:color="C00000"{shadow}/>"#)
            })
            .collect::<Vec<_>>()
            .concat();
        let paragraph = format!(
            r#"<w:p><w:pPr><w:pBdr>{sides}</w:pBdr></w:pPr><w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>a</w:t></w:r></w:p>"#
        );
        let body = direction.map_or_else(
            || paragraph.clone(),
            |direction| {
                let cell = format!(r#"<w:tcPr><w:textDirection w:val="{direction}"/></w:tcPr>"#);
                let height = r#"<w:trHeight w:val="3000" w:hRule="exact"/>"#;
                table("", &[3000], &[(height, &[&(cell + &paragraph)])])
            },
        );
        let target = on_base_with(|profile| {
            profile
                .with_variant(BoxCorners::Nested)
                .with_variant(BorderTextEdge::Rounded)
                .with_variant(BottomBorderParts::Stacked)
                .with_variant(rule)
        });
        let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
        red_line_widths(&painted(&list))
    };
    let (written, mirrored) = (vec![9, 3, 9, 3], vec![9, 3, 3, 9]);
    let all = [true; 4];
    assert_eq!(
        lines(all, ShadowedBorderSides::AsWritten, None),
        (written.clone(), written.clone())
    );
    assert_eq!(
        lines(all, ShadowedBorderSides::Mirrored, None),
        (mirrored.clone(), mirrored.clone())
    );
    // Each side goes by its own shadow.
    assert_eq!(
        lines(
            [false, false, true, false],
            ShadowedBorderSides::Mirrored,
            None
        ),
        (written.clone(), mirrored)
    );
    assert_eq!(
        lines(
            [true, true, false, false],
            ShadowedBorderSides::Mirrored,
            None
        ),
        (written.clone(), written)
    );
    // In text that reads down the page, the sides at the right and the bottom of the page do so:
    // its top and its right side. In text that reads up it, the order stays as it was.
    assert_eq!(
        lines(all, ShadowedBorderSides::Mirrored, Some("tbRl")),
        (vec![3, 9, 9, 3], vec![9, 3, 3, 9])
    );
    assert_eq!(
        lines(all, ShadowedBorderSides::Mirrored, Some("btLr")),
        lines(all, ShadowedBorderSides::AsWritten, Some("btLr"))
    );
}

#[test]
fn mirrors_the_bands_of_a_shadowed_text_border_where_the_target_does() {
    // Word 16 for Windows: the top of a `threeDEmboss` text border is light, middle and dark from
    // the top, and its bottom with a shadow dark, middle and light.
    let shades = |rule: ShadowedBorderSides| {
        let body = r#"<w:p><w:r><w:rPr><w:bdr w:val="threeDEmboss" w:sz="18" w:space="0" w:color="C00000" w:shadow="1"/></w:rPr><w:t>aaaaaaaaaaaaaaaaaaaa</w:t></w:r></w:p>"#;
        let target = on_base_with(|profile| {
            profile
                .with_variant(ThreeDBorders::Bands)
                .with_variant(rule)
        });
        let list = pass_with(body, (NORMAL, None), None, Numbering::default(), target).list;
        let across: std::collections::BTreeMap<i64, u8> = painted(&list)
            .iter()
            .filter(|r| r.2 > 100 * DOT && r.4 != (0, 0, 0))
            .map(|r| (r.1, r.4.0))
            .collect();
        across.into_values().collect::<Vec<u8>>()
    };
    let written = shades(ShadowedBorderSides::AsWritten);
    let [light, middle, dark, ..] = written[..] else {
        panic!("the bands of the top: {written:?}");
    };
    assert!(light > middle && middle > dark, "{written:?}");
    assert_eq!(written, [light, middle, dark, light, middle, dark]);
    assert_eq!(
        shades(ShadowedBorderSides::Mirrored),
        [light, middle, dark, dark, middle, light]
    );
}
