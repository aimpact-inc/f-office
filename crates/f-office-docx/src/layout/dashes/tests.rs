//! Tests of the dashes of border lines.

use f_office_paint::{GroupPlaces, Item, Orientation, Page, PathCommand, Rgb};
use f_office_units::Length;

use super::Direction;
use crate::layout::testing::drawn_items;
use crate::props::{DashStyle, PieceStyle};

/// The dashes of a piece from 0 to `end` units along, `width` units across, as start and end
/// along it, as the PDF writer draws them.
fn dash_spans(dash: DashStyle, end: i64, width: i64, direction: Direction) -> Vec<(i64, i64)> {
    spans_between(dash, (0, end), width, direction)
}

/// The dashes of a piece from `start` to `end` units along the page, `width` units across, as
/// start and end along it, as the PDF writer draws them without offsets ([`drawn_items`]).
fn spans_between(
    dash: DashStyle,
    (start, end): (i64, i64),
    width: i64,
    direction: Direction,
) -> Vec<(i64, i64)> {
    let u = Length::from_units;
    let piece = if direction == Direction::Across {
        f_office_units::Edges {
            left: u(start),
            top: u(50),
            right: u(end),
            bottom: u(50 + width),
        }
    } else {
        f_office_units::Edges {
            left: u(50),
            top: u(start),
            right: u(50 + width),
            bottom: u(end),
        }
    };
    let (item, _) = super::drawn_piece(piece, (Some(dash), Rgb::BLACK), direction, 0);
    let page = Page::new(u(100_000), u(100_000), Orientation::Portrait, vec![item]);
    drawn_items(&page)
        .into_iter()
        .filter_map(|item| match item {
            Item::Rect(b) if direction == Direction::Across => {
                Some((b.x.units(), (b.x + b.width).units()))
            }
            Item::Rect(b) => Some((b.y.units(), (b.y + b.height).units())),
            _ => None,
        })
        .collect()
}

#[test]
fn lays_the_dashes_a_repeat_past_the_end_under_the_clip_of_the_piece() {
    // Dots of two units every four from 0, on a piece to 10: the layout lays them on to the end
    // of the repeat past 10, uncut, under the piece's box, so that the writer cuts them where it
    // places the piece's end.
    let u = Length::from_units;
    let piece = f_office_units::Edges {
        left: u(0),
        top: u(50),
        right: u(10),
        bottom: u(52),
    };
    let (item, limited) = super::drawn_piece(
        piece,
        (Some(DashStyle::Dotted), Rgb::BLACK),
        Direction::Across,
        0,
    );
    assert!(!limited);
    let Item::Group(group) = item else {
        unreachable!("a dashed piece is a group of its dashes")
    };
    assert_eq!(group.places, GroupPlaces::Dashes { across: true });
    assert!(group.clip.is_some());
    let spans: Vec<_> = group
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Rect(b) => Some((b.x.units(), (b.x + b.width).units())),
            _ => None,
        })
        .collect();
    assert_eq!(spans, [(0, 2), (4, 6), (8, 10), (12, 14)]);
}

#[test]
fn dashes_a_piece_from_its_start_and_cuts_the_last_dash_at_its_end() {
    assert_eq!(
        dash_spans(DashStyle::Dotted, 10, 2, Direction::Across),
        [(0, 2), (4, 6), (8, 10)]
    );
    assert_eq!(
        dash_spans(DashStyle::Dotted, 9, 2, Direction::Across),
        [(0, 2), (4, 6), (8, 9)]
    );
    assert_eq!(
        dash_spans(DashStyle::Dashed, 9, 1, Direction::Down),
        [(0, 3), (4, 7), (8, 9)]
    );
    assert_eq!(
        dash_spans(DashStyle::DotDash, 14, 1, Direction::Across),
        [(0, 3), (4, 5), (6, 9), (10, 11), (12, 14)]
    );
    assert_eq!(
        dash_spans(DashStyle::DotDotDash, 13, 1, Direction::Down),
        [(0, 3), (4, 5), (6, 7), (8, 11), (12, 13)]
    );
    // A junction square, as long as the line is wide, is one whole dash.
    assert_eq!(
        dash_spans(DashStyle::Dotted, 2, 2, Direction::Across),
        [(0, 2)]
    );
}

#[test]
fn fixes_the_dashes_of_a_small_gap_line_to_the_page() {
    // Dashes of four widths and gaps of one, from the page's edge: a piece from 7 to 31 units
    // of a line 2 units wide starts in the dash from 0 to 8, and its last dash is cut at 31.
    assert_eq!(
        spans_between(DashStyle::SmallGap, (7, 31), 2, Direction::Across),
        [(7, 8), (10, 18), (20, 28), (30, 31)]
    );
    // A piece that starts in a gap starts with the next dash, and so does one that runs down.
    assert_eq!(
        spans_between(DashStyle::SmallGap, (9, 21), 2, Direction::Down),
        [(10, 18), (20, 21)]
    );
    // From the page's edge, the pattern is the style's own.
    assert_eq!(
        dash_spans(DashStyle::SmallGap, 12, 1, Direction::Across),
        [(0, 4), (5, 9), (10, 12)]
    );
}

#[test]
fn counts_a_repeat_more_for_dashes_fixed_to_the_page() {
    let u = Length::from_units;
    let piece = f_office_units::Edges {
        left: u(9),
        top: u(0),
        right: u(31),
        bottom: u(2),
    };
    let drawn = super::dashes(piece, DashStyle::SmallGap, Direction::Across).len();
    assert!(super::dash_count(piece, DashStyle::SmallGap, Direction::Across) >= drawn);
}

#[test]
fn keeps_squares_at_the_ends_of_small_gap_lines_alone() {
    assert!(super::squares_at_ends(Some(DashStyle::SmallGap)));
    assert!(!super::squares_at_ends(Some(DashStyle::Dashed)));
    assert!(!super::squares_at_ends(None));
}

/// The corners of the outlines of the waves of `style` in a piece from `start` to `end` along the
/// page and from 0 to 16 across it, as places along and across the line.
fn wave_corners(
    style: PieceStyle,
    (start, end): (i64, i64),
    direction: Direction,
) -> Vec<(i64, i64)> {
    let u = Length::from_units;
    let piece = match direction {
        Direction::Across => f_office_units::Edges {
            left: u(start),
            top: u(0),
            right: u(end),
            bottom: u(16),
        },
        Direction::Down => f_office_units::Edges {
            left: u(0),
            top: u(start),
            right: u(16),
            bottom: u(end),
        },
    };
    super::waves::outlines(piece, style, direction)
        .iter()
        .filter_map(|command| match (command, direction) {
            (PathCommand::MoveTo(p) | PathCommand::LineTo(p), Direction::Across) => {
                Some((p.x.units(), p.y.units()))
            }
            (PathCommand::MoveTo(p) | PathCommand::LineTo(p), Direction::Down) => {
                Some((p.y.units(), p.x.units()))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn fixes_the_waves_to_the_page() {
    // A wave 16 high is 32 long: across the page it is at the bottom at each multiple of 32 and
    // at the top halfway, and down the page at the left and at the right.
    for (direction, first, second) in [(Direction::Across, 14, 0), (Direction::Down, 0, 14)] {
        for start in [64, 70, 95] {
            let corners = wave_corners(PieceStyle::Wave, (start, 200), direction);
            assert!(corners.contains(&(64, first)));
            assert!(corners.contains(&(80, second)));
            assert!(corners.iter().any(|corner| corner.0 <= start));
            assert!(corners.iter().any(|corner| corner.0 >= 200));
        }
    }
}

#[test]
fn lays_the_two_waves_of_double_wave_beside_each_other() {
    // Each is half as high and half as long as the line's one wave would be.
    let corners = wave_corners(PieceStyle::DoubleWave, (64, 200), Direction::Across);
    for corner in [(64, 7), (72, 0), (64, 15), (72, 8)] {
        assert!(corners.contains(&corner), "{corner:?}");
    }
}

#[test]
fn slants_the_strokes_of_dash_dot_stroked_back_along_the_line() {
    let corners = wave_corners(PieceStyle::DashDotStroked, (64, 200), Direction::Across);
    // A dash of five strokes 2 wide, and a dot, each repeat of 32.
    for from in [64, 68, 72, 76, 80, 88, 96] {
        let stroke = [(from, 0), (from + 2, 0), (from - 14, 16), (from - 16, 16)];
        assert!(corners.windows(4).any(|w| w == stroke), "{from}");
    }
    assert!(!corners.contains(&(84, 0)));
}

#[test]
fn counts_the_waves_of_a_line_for_the_limit() {
    let u = Length::from_units;
    let piece = f_office_units::Edges {
        left: u(9),
        top: u(0),
        right: u(1000),
        bottom: u(16),
    };
    for style in [
        PieceStyle::Wave,
        PieceStyle::DoubleWave,
        PieceStyle::DashDotStroked,
    ] {
        let look = (Some(DashStyle::Pieces(style)), Rgb::BLACK);
        let (item, limited) = super::drawn_piece(piece, look, Direction::Across, 0);
        let painted = crate::layout::page_items::painted(&item);
        assert!(!limited);
        assert!(painted > 20);
        assert!(painted <= super::waves::count(piece, style, Direction::Across));
        // One item below the limit, there is room for a line but not for its waves.
        let held = crate::params::MAX_DASHED_PAGE_ITEMS - 1;
        let (item, limited) = super::drawn_piece(piece, look, Direction::Across, held);
        assert!(limited && matches!(item, Item::Rect(_)));
    }
}
