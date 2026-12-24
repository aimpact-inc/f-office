//! The waves and the strokes that a border line of `wave`, `doubleWave` or `dashDotStroked` of a
//! table, a cell or a paragraph shows along its band, on a target that draws them
//! (`WaveBorders::Waves`). The pattern is fixed to the page, as if it started at the page's left
//! or top edge, so that the pieces of one line, and the lines of cells side by side, show one
//! pattern that runs on.

use f_office_paint::{PathCommand, PathItem, Point};
use f_office_units::{Edges, Length};

use super::{Direction, along_and_across};
use crate::params::{DASH_DOT_STROKES, WAVE_BORDER_PIXELS};
use crate::props::PieceStyle;

/// The commands of the outline of one wave: two points on each edge of its line.
const REPEAT_COMMANDS: usize = 4;

/// The commands of the outline of one stroke: its four corners and its close.
const STROKE_COMMANDS: usize = 5;

/// How many waves the path of a line of waves holds, or strokes of as many commands, at least one.
pub(in crate::layout) fn painted(path: &PathItem) -> usize {
    (path.commands.len() / REPEAT_COMMANDS).max(1)
}

/// The length of the pattern of `style` along a line `width` wide: a wave is twice as long as it
/// is high, and the waves of `doubleWave` are half as high as the line is wide.
fn repeat(style: PieceStyle, width: Length) -> Length {
    match style {
        PieceStyle::Wave | PieceStyle::DashDotStroked => width * 2,
        PieceStyle::DoubleWave => width,
    }
}

/// At least as many waves as [`painted`] counts in the outlines of the piece `b` of a line of
/// `style` ([`outlines`]).
pub(super) fn count(b: Edges<Length>, style: PieceStyle, direction: Direction) -> usize {
    let (start, end, width) = along_and_across(b, direction);
    let repeats = (end - start).units().max(0) / repeat(style, width).units().max(1) + 4;
    let lines = match style {
        PieceStyle::Wave => 1,
        PieceStyle::DoubleWave => 2,
        PieceStyle::DashDotStroked => {
            (DASH_DOT_STROKES.len() * STROKE_COMMANDS).div_ceil(REPEAT_COMMANDS)
        }
    };
    usize::try_from(repeats)
        .unwrap_or(usize::MAX)
        .saturating_mul(lines)
}

/// The outlines of the waves or the strokes of `style` in the piece `b` of a line that runs in
/// `direction`, whose width across is positive. They run on past the piece's ends; the clip of
/// the piece's box cuts them ([`super::drawn_piece`]).
pub(super) fn outlines(
    b: Edges<Length>,
    style: PieceStyle,
    direction: Direction,
) -> Vec<PathCommand> {
    let (start, end, width) = along_and_across(b, direction);
    let across = match direction {
        Direction::Across => b.top,
        Direction::Down => b.left,
    };
    let repeat = repeat(style, width);
    // A stroke leans back along the line as it goes across the page, so that the strokes of a
    // line across and of one down lie alike.
    let lean = match style {
        PieceStyle::Wave | PieceStyle::DoubleWave => Length::ZERO,
        PieceStyle::DashDotStroked => across,
    };
    let into = (start + lean).units().rem_euclid(repeat.units().max(1));
    let first = start - Length::from_units(into);
    let starts: Vec<Length> = std::iter::successors(Some(first - repeat), |&at| Some(at + repeat))
        .take_while(|&at| at < end + repeat)
        .collect();
    let point = |(along, depth): (Length, Length)| match direction {
        Direction::Across => Point {
            x: along,
            y: across + depth,
        },
        Direction::Down => Point {
            x: across + depth,
            y: along,
        },
    };
    let mut out = Vec::new();
    match style {
        PieceStyle::Wave => out.extend(outline(
            wave(&starts, repeat, (Length::ZERO, width), direction),
            point,
        )),
        PieceStyle::DoubleWave => {
            let half = width.div_round(2);
            for from in [Length::ZERO, half] {
                out.extend(outline(
                    wave(&starts, repeat, (from, half), direction),
                    point,
                ));
            }
        }
        PieceStyle::DashDotStroked => {
            let pixel = |pixels: i64| (width * pixels).div_round(WAVE_BORDER_PIXELS);
            for &at in &starts {
                for offset in DASH_DOT_STROKES {
                    let (from, to) = (at + pixel(offset), at + pixel(offset + 1));
                    let stroke = vec![
                        (from, Length::ZERO),
                        (to, Length::ZERO),
                        (to - width, width),
                        (from - width, width),
                    ];
                    out.extend(outline(stroke, point));
                }
            }
        }
    }
    out
}

/// The outline of a wave's line, along its upper edge and back along its lower one, in places
/// along the line and across it from its top or left edge: a zigzag over `height` from `from` on,
/// each repeat of which, of the length `repeat` from `starts`, starts at the bottom of a line
/// across and at the left of a line down.
fn wave(
    starts: &[Length],
    repeat: Length,
    (from, height): (Length, Length),
    direction: Direction,
) -> Vec<(Length, Length)> {
    // The line is one pixel of a band of `WAVE_BORDER_PIXELS`; a slope of 45 degrees makes it
    // as high as it is long, and the crests end where the band ends.
    let thick = repeat.div_round(WAVE_BORDER_PIXELS * 2);
    let (near, far) = (from, from + height - thick);
    let (first, second) = match direction {
        Direction::Across => (far, near),
        Direction::Down => (near, far),
    };
    let turns: Vec<(Length, Length)> = starts
        .iter()
        .flat_map(|&at| [(at, first), (at + repeat.div_round(2), second)])
        .collect();
    let lower = turns.iter().rev().map(|&(at, y)| (at, y + thick));
    turns.iter().copied().chain(lower).collect()
}

/// The closed outline through `corners`, each placed on the page by `point`.
fn outline(
    corners: Vec<(Length, Length)>,
    point: impl Fn((Length, Length)) -> Point,
) -> Vec<PathCommand> {
    let mut commands: Vec<PathCommand> = corners
        .into_iter()
        .enumerate()
        .map(|(index, corner)| match index {
            0 => PathCommand::MoveTo(point(corner)),
            _ => PathCommand::LineTo(point(corner)),
        })
        .collect();
    commands.push(PathCommand::Close);
    commands
}
