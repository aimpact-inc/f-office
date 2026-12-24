//! Tests of the joints of a table's lines, on lines in units: two lines of 2 units with a gap
//! of 2 between them on each side, whose box is 6 units square at 100 units from the corner.

use f_office_paint::{Point, Rgb};
use f_office_units::{Edges, Length};

use super::super::{DrawnLine, Junction};
use super::{joints, keeps, square_color};
use crate::props::{Border, BorderParts, Color};

/// A border whose likeness tells the joints apart: two sides of one `width` draw the same
/// lines, two of other widths differ.
fn border(width: i64) -> Border {
    let width = Length::from_eighth_points(width).expect("a whole number of units");
    Border::new(BorderParts::single(width), Length::ZERO, Color::Auto)
}

/// A rectangle from `left` to `right` across and from `top` to `bottom` down, in units.
fn edges(left: i64, top: i64, right: i64, bottom: i64) -> Edges<Length> {
    let u = Length::from_units;
    Edges {
        left: u(left),
        top: u(top),
        right: u(right),
        bottom: u(bottom),
    }
}

/// The lines of the side `number` of `border` across from `left` to `right`, at the bands
/// `bands` down.
fn across(
    number: usize,
    border: Border,
    (left, right): (i64, i64),
    bands: &[(i64, i64)],
) -> Vec<DrawnLine> {
    bands
        .iter()
        .map(|&(top, bottom)| DrawnLine {
            edges: edges(left, top, right, bottom),
            color: Rgb::default(),
            dash: None,
            side: Some((number, border)),
            closing: false,
        })
        .collect()
}

/// The lines of the side `number` of `border` down from `top` to `bottom`, at the bands
/// `bands` across.
fn down(
    number: usize,
    border: Border,
    (top, bottom): (i64, i64),
    bands: &[(i64, i64)],
) -> Vec<DrawnLine> {
    bands
        .iter()
        .map(|&(left, right)| DrawnLine {
            edges: edges(left, top, right, bottom),
            color: Rgb::default(),
            dash: None,
            side: Some((number, border)),
            closing: false,
        })
        .collect()
}

/// The two bands of a side of two lines at 100 units.
const DOUBLE: [(i64, i64); 2] = [(100, 102), (104, 106)];

/// The square of the joint's sides 1 and 2 where the line across from `top` meets the line
/// down from `left`.
fn square(left: i64, top: i64) -> Junction {
    Junction {
        edges: edges(left, top, left + 2, top + 2),
        color: Rgb::default(),
        waves: None,
        count: 1,
        sides: (Some(1), Some(2)),
    }
}

/// Whether the joints of `horizontal` and `vertical` ink each square of the two lines of each
/// side, row by row, and keep the gap pieces of the lines across (row by row) and down (column
/// by column).
fn pattern(horizontal: &[DrawnLine], vertical: &[DrawnLine], above: &[Point]) -> [[bool; 2]; 4] {
    let found = joints(horizontal, vertical, above);
    let squares = [100, 104]
        .map(|top| [100, 104].map(|left| square_color(&found, &square(left, top)).is_some()));
    let gaps_across = [100, 104].map(|top| keeps(&found, Some(1), edges(102, top, 104, top + 2)));
    let gaps_down = [100, 104].map(|left| keeps(&found, Some(2), edges(left, 102, left + 2, 104)));
    let [first, second] = squares;
    [first, second, gaps_across, gaps_down]
}

#[test]
fn two_sides_that_draw_the_same_lines_cross_with_each_line_turning_away() {
    let horizontal = across(1, border(4), (0, 200), &DOUBLE);
    let vertical = down(2, border(4), (100, 200), &DOUBLE);
    let above = [
        Point {
            x: Length::from_units(100),
            y: Length::from_units(100),
        },
        Point {
            x: Length::from_units(104),
            y: Length::from_units(100),
        },
    ];
    // Every square is inked, and no line crosses the other side's gap.
    assert_eq!(
        pattern(&horizontal, &vertical, &above),
        [[true; 2], [true; 2], [false; 2], [false; 2]]
    );
}

#[test]
fn two_sides_that_draw_the_same_lines_nest_at_a_corner() {
    let horizontal = across(1, border(4), (100, 200), &DOUBLE);
    let vertical = down(2, border(4), (100, 200), &DOUBLE);
    // The outer lines run out to the corner; the inner lines meet at the inner square.
    assert_eq!(
        pattern(&horizontal, &vertical, &[]),
        [[true, true], [true, true], [true, false], [true, false]]
    );
    let found = joints(&horizontal, &vertical, &[]);
    assert!(keeps(&found, Some(1), edges(104, 100, 106, 102)));
}

#[test]
fn of_two_sides_that_differ_the_wider_or_the_running_one_is_over() {
    let horizontal = across(1, border(4), (0, 200), &DOUBLE);
    let vertical = down(2, border(6), (100, 200), &DOUBLE);
    let above = [100, 104].map(|x| Point {
        x: Length::from_units(x),
        y: Length::from_units(100),
    });
    // At a cross of sides as wide as each other, the lines across run through and the lines
    // down stop at their edges.
    assert_eq!(
        pattern(&horizontal, &vertical, &above),
        [[true; 2], [true; 2], [true; 2], [false; 2]]
    );
    // At a cross with the wider side down, the lines down run through and the lines across
    // stop at their edges.
    let wide = down(2, border(6), (100, 200), &[(98, 100), (104, 110)]);
    let above = [98, 104].map(|x| Point {
        x: Length::from_units(x),
        y: Length::from_units(100),
    });
    let found = joints(&horizontal, &wide, &above);
    assert!(!keeps(&found, Some(1), edges(100, 100, 104, 102)));
    assert!(keeps(&found, Some(2), edges(98, 102, 100, 104)));
    // At a T whose vertical side runs on, the vertical side is over.
    let stem = across(1, border(4), (100, 200), &DOUBLE);
    let above = [100, 104].map(|x| Point {
        x: Length::from_units(x),
        y: Length::from_units(100),
    });
    assert_eq!(
        pattern(&stem, &vertical, &above),
        [[true; 2], [true; 2], [false; 2], [true; 2]]
    );
}

#[test]
fn single_lines_dashed_sides_and_lines_without_a_side_make_no_joint() {
    let one = [(100, 102)];
    let lines = across(1, border(4), (0, 200), &one);
    assert_eq!(
        joints(&lines, &down(2, border(4), (100, 200), &one), &[]),
        []
    );
    let mut dashed = across(1, border(4), (0, 200), &DOUBLE);
    for line in &mut dashed {
        line.dash = Some(crate::props::DashStyle::Dashed);
    }
    assert_eq!(
        joints(&dashed, &down(2, border(4), (100, 200), &DOUBLE), &[]),
        []
    );
    let unmarked: Vec<DrawnLine> = across(1, border(4), (0, 200), &DOUBLE)
        .into_iter()
        .map(|line| DrawnLine { side: None, ..line })
        .collect();
    assert_eq!(
        joints(&unmarked, &down(2, border(4), (100, 200), &DOUBLE), &[]),
        []
    );
    assert!(keeps(&[], None, edges(0, 0, 1, 1)));
}
