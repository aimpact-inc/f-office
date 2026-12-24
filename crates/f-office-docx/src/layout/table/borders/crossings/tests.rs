//! Tests of the crossings, on lines in units: a vertical side 6 units wide at 100 units across,
//! and sides across from 100 units down, whose box is the square from there.

use f_office_paint::{Point, Rgb};
use f_office_units::{Edges, Length};

use super::super::{DrawnLine, Junction, junctions};
use super::{Drawn, LineAbove, RowLines, cover_crossings};
use crate::props::{Border, BorderParts, Color, DashStyle};

const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };
const BLUE: Rgb = Rgb { r: 0, g: 0, b: 255 };
const PINK: Rgb = Rgb {
    r: 255,
    g: 128,
    b: 128,
};

/// The bands of a side of one line of 6 units, of one of 2, and of a side of two lines of 2.
const THICK: &[(i64, i64)] = &[(100, 106)];
const THIN: &[(i64, i64)] = &[(102, 104)];
const THIN_ACROSS: &[(i64, i64)] = &[(100, 102)];
const DOUBLE: &[(i64, i64)] = &[(100, 102), (104, 106)];

/// A side of a cell's border: its bands, its color, and its dashes.
type Look = (&'static [(i64, i64)], Rgb, Option<DashStyle>);

/// The border of a side, whose weight follows its bands: as wide as they are together.
fn border((bands, color, _): Look) -> Border {
    let width = bands.iter().map(|(start, end)| end - start).sum();
    let width = Length::from_eighth_points(width).expect("a whole number of units");
    Border::new(
        BorderParts::single(width),
        Length::ZERO,
        Color::Rgb([color.r, color.g, color.b]),
    )
}

fn edges([left, top, right, bottom]: [i64; 4]) -> Edges<Length> {
    let u = Length::from_units;
    Edges {
        left: u(left),
        top: u(top),
        right: u(right),
        bottom: u(bottom),
    }
}

/// The lines of the side `number` of the look `look`, each at the place that `place` gives for
/// its band.
fn lines(number: usize, look: Look, place: impl Fn((i64, i64)) -> [i64; 4]) -> Vec<DrawnLine> {
    let (bands, color, dash) = look;
    (bands.iter())
        .map(|&band| DrawnLine {
            edges: edges(place(band)),
            color,
            dash,
            side: Some((number, border(look))),
            closing: false,
        })
        .collect()
}

/// The sides that meet at a crossing, from above, the left, the right and below.
type Arms = [Option<Look>; 4];

/// The row below the crossing of `arms`: what its crossings draw, and its junctions.
fn crossing([up, left, right, down]: Arms, first: bool) -> (Vec<Drawn>, Vec<Junction>) {
    let down = down.map_or_else(Vec::new, |look| lines(0, look, |(a, b)| [a, 100, b, 200]));
    let box_end = down.iter().map(|line| line.edges.right).max();
    let box_end = box_end.map_or(106, Length::units);
    let left = left.map_or_else(Vec::new, |look| lines(1, look, |(a, b)| [0, a, box_end, b]));
    let right = right.map_or_else(Vec::new, |look| lines(2, look, |(a, b)| [100, a, 200, b]));
    let across = [left, right].concat();
    let above = up.map_or_else(Vec::new, |look| lines(3, look, |(a, b)| [a, 0, b, 100]));
    let above = LineAbove::all(&above);
    let points: Vec<Point> = above.iter().map(|line| line.at).collect();
    let mut squares = junctions(&across, &down, &points);
    let row = RowLines {
        above: &above,
        band: (across.is_empty()).then_some(Length::from_units(106)),
        foot: false,
        first,
    };
    (
        cover_crossings((&across, &down), row, &mut squares),
        squares,
    )
}

/// The colors that the box of the crossing of `arms` shows, dot by dot in units: at each of the
/// centers of the squares of 2 units, row by row.
fn shown(arms: Arms, first: bool) -> [[Option<Rgb>; 3]; 3] {
    let (drawn, squares) = crossing(arms, first);
    let inked = (drawn.iter())
        .flat_map(|drawn| drawn.inked.iter().map(|ink| (ink.edges, ink.color)))
        .chain(squares.iter().map(|square| (square.edges, square.color)));
    let inked: Vec<_> = inked.collect();
    [101, 103, 105].map(|y| {
        [101, 103, 105].map(|x| {
            let (x, y) = (Length::from_units(x), Length::from_units(y));
            let holds = |e: Edges<Length>| e.left < x && x < e.right && e.top < y && y < e.bottom;
            (inked.iter().rev())
                .find(|&&(edges, _)| holds(edges))
                .map(|&(_, color)| color)
        })
    })
}

const fn solid(bands: &'static [(i64, i64)], color: Rgb) -> Look {
    (bands, color, None)
}

/// The one color of the top of the box of the crossing of `arms` between two rows.
fn covers(arms: Arms) -> Option<Rgb> {
    let [top, ..] = shown(arms, false);
    let [color, ..] = top;
    assert_eq!(top, [color; 3]);
    color
}

#[test]
fn covers_a_crossing_with_the_line_that_word_shows_there() {
    let (red, blue) = (Some(solid(THICK, RED)), Some(solid(THICK, BLUE)));
    let (pink, thin) = (Some(solid(THICK, PINK)), Some(solid(THIN_ACROSS, BLUE)));
    // Without a line across, as inside merged cells, the upper line covers the box, and a line
    // that runs on past thin lines covers it too.
    assert_eq!(covers([red, None, None, blue]), Some(RED));
    assert_eq!(covers([red, thin, thin, blue]), Some(RED));
    // Of two lines as heavy that both run on, the one across covers the box, and of a line that
    // ends there and one that runs on down, the darker one.
    assert_eq!(covers([red, blue, blue, red]), Some(BLUE));
    assert_eq!(covers([pink, blue, None, pink]), Some(BLUE));
    assert_eq!(covers([blue, pink, None, blue]), Some(BLUE));
    // A dashed line gives way to a solid one.
    let dashed: Option<Look> = Some((THICK, BLUE, Some(DashStyle::Dashed)));
    assert_eq!(covers([red, None, dashed, red]), Some(RED));
}

#[test]
fn draws_the_line_that_turns_or_the_right_one_where_no_line_runs_on() {
    let (thick, thin) = (Some(solid(THICK, RED)), Some(solid(THIN_ACROSS, BLUE)));
    let down = Some(solid(THIN, BLUE));
    // Between two rows the heavier line across covers the box, and one from the left ends as
    // far right as it is high, under the thinner line on the right.
    let (drawn, _) = crossing([None, thick, thin, down], false);
    let [drawn] = drawn.as_slice() else {
        panic!("one crossing, not {drawn:?}");
    };
    let colors: Vec<Rgb> = drawn.inked.iter().map(|ink| ink.color).collect();
    assert_eq!(colors, [RED]);
    let past: Vec<_> = drawn
        .past
        .iter()
        .map(|ink| (ink.edges, ink.color))
        .collect();
    assert_eq!(past, [(edges([104, 100, 108, 106]), RED)]);
    // On the table's top line the right one covers it.
    let (wide, double) = (Some(solid(THICK, RED)), Some(solid(DOUBLE, BLUE)));
    let gap = [None; 3];
    let red = [Some(RED); 3];
    assert_eq!(
        shown([None, wide, double, Some(solid(THIN_ACROSS, PINK))], true)[1][0],
        None
    );
    assert_eq!(shown([None, double, wide, wide], true), [red; 3]);
    let blue = [Some(BLUE); 3];
    assert_eq!(shown([None, thick, double, wide], false), [red; 3]);
    assert_eq!(
        shown([wide, double, double, None], false),
        [blue, gap, blue]
    );
}

#[test]
fn nests_the_lines_of_sides_that_draw_the_same_lines() {
    let double = Some(solid(DOUBLE, BLUE));
    let (all, ends) = ([Some(BLUE); 3], [Some(BLUE), None, Some(BLUE)]);
    // At a cross every line turns away from the middle, at a T the line that meets no other
    // runs through, and at a corner the outer lines meet at the corner.
    assert_eq!(shown([double; 4], false), [ends, [None; 3], ends]);
    assert_eq!(
        shown([None, double, double, double], true),
        [all, [None; 3], ends]
    );
    let first = [Some(BLUE), None, None];
    assert_eq!(
        shown([None, None, double, double], true),
        [all, first, ends]
    );
    // Below the row above, they nest with its line too, where no line goes on down.
    assert_eq!(
        shown([double, None, double, None], false),
        [ends, first, all]
    );
}

#[test]
fn starts_a_dashed_line_afresh_at_a_thicker_line_that_ends_there() {
    let dashed: Option<Look> = Some((THIN_ACROSS, BLUE, Some(DashStyle::Dashed)));
    let (drawn, _) = crossing([Some(solid(THICK, RED)), dashed, dashed, None], false);
    let inked: Vec<_> = (drawn.iter().flat_map(|drawn| &drawn.inked))
        .map(|ink| (ink.edges, ink.dash.is_some()))
        .collect();
    assert_eq!(
        inked,
        [
            (edges([100, 100, 102, 102]), false),
            (edges([102, 100, 106, 102]), true),
            (edges([106, 100, 108, 102]), false),
        ]
    );
}

#[test]
fn leaves_the_junctions_of_lines_that_make_no_whole_side() {
    let double = lines(1, (DOUBLE, BLUE, None), |(a, b)| [0, a, 200, b]);
    let mut down = lines(0, (DOUBLE, BLUE, None), |(a, b)| [a, 100, b, 200]);
    if let Some(line) = down.last_mut() {
        line.edges.bottom = Length::from_units(150);
    }
    let row = RowLines {
        above: &[],
        band: None,
        foot: false,
        first: true,
    };
    let mut squares = junctions(&double, &down, &[]);
    let before = squares.clone();
    assert_eq!(cover_crossings((&double, &down), row, &mut squares), []);
    assert_eq!(squares, before);
}

#[test]
fn does_not_add_closing_crossings_on_a_page_foot() {
    let left = lines(1, (THIN_ACROSS, BLUE, None), |(a, b)| [0, a, 102, b]);
    let right = lines(2, (THIN_ACROSS, BLUE, None), |(a, b)| [100, a, 200, b]);
    let across = [left, right].concat();
    let down = lines(0, (THIN_ACROSS, BLUE, None), |(a, b)| [a, 50, b, 102]);
    let row = RowLines {
        above: &[],
        band: None,
        foot: true,
        first: false,
    };
    let mut squares = junctions(&across, &down, &[]);
    let drawn = cover_crossings((&across, &down), row, &mut squares);
    assert!(
        drawn.is_empty(),
        "expected no foot closing crossing, got {drawn:?}"
    );
}

#[test]
fn keeps_dashed_restart_square_clamped_and_out_of_crossing_box() {
    let dashed: Option<Look> = Some((THIN_ACROSS, BLUE, Some(DashStyle::Dashed)));
    let (drawn, _) = crossing([Some(solid(THICK, RED)), dashed, dashed, None], false);
    let [entry] = drawn.as_slice() else {
        panic!("expected one crossing, got {drawn:?}");
    };
    assert_eq!(entry.edges, edges([100, 100, 106, 102]));
    assert_eq!(entry.cuts, [edges([106, 100, 108, 102])]);

    // A narrow right dashed arm clamps its restart square to its own right edge.
    let up = LineAbove::all(&lines(3, solid(THICK, RED), |(a, b)| [a, 0, b, 100]));
    let left = lines(1, (THIN_ACROSS, BLUE, Some(DashStyle::Dashed)), |(a, b)| {
        [0, a, 106, b]
    });
    let short_right = lines(2, (THIN_ACROSS, BLUE, Some(DashStyle::Dashed)), |(a, b)| {
        [100, a, 107, b]
    });
    let across = [left, short_right].concat();
    let row = RowLines {
        above: &up,
        band: None,
        foot: false,
        first: false,
    };
    let mut squares = junctions(&across, &[], &up.iter().map(|l| l.at).collect::<Vec<_>>());
    let drawn = cover_crossings((&across, &[]), row, &mut squares);
    let [entry] = drawn.as_slice() else {
        panic!("expected one crossing, got {drawn:?}");
    };
    assert_eq!(entry.edges.right, Length::from_units(106));
    assert_eq!(entry.cuts, [edges([106, 100, 107, 102])]);
}
