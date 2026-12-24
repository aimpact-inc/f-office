//! The boxes where the vertical lines of a row and of the row above it meet the lines between
//! the two rows: which of the lines covers the box. Word 16 draws each such box in one color.

use f_office_paint::{Point, Rgb};
use f_office_units::{Edges, Length};

use super::{DrawnLine, Junction};
use crate::layout::dashes::Direction;
use crate::layout::decisions::darkness;
use crate::props::DashStyle;

/// A vertical line of a row that ends at the row's bottom, as the row below meets it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout::table) struct LineAbove {
    /// The line's left edge and its bottom.
    pub(in crate::layout::table) at: Point,
    /// The line's width.
    pub(in crate::layout::table) width: Length,
    /// The line's color.
    pub(in crate::layout::table) color: Rgb,
    /// The style of the waves that the line shows, if any.
    pub(in crate::layout::table) waves: Option<DashStyle>,
    /// Whether the line is the whole of its side: a side of one line, without dashes.
    pub(in crate::layout::table) whole: bool,
}

impl LineAbove {
    /// The line `line` as the row below meets it.
    pub(super) fn of(line: &DrawnLine) -> Self {
        Self {
            at: Point {
                x: line.edges.left,
                y: line.edges.bottom,
            },
            width: line.edges.width(),
            color: line.color,
            waves: line.waves(),
            whole: whole(line),
        }
    }
}

/// Whether a line is a side of one line, without dashes.
fn whole(line: &DrawnLine) -> bool {
    !line.breaks()
        && line
            .side
            .is_some_and(|(_, border)| border.lines().len() == 1)
}

/// A line that reaches a crossing: its thickness and its color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Arm {
    thick: Length,
    color: Rgb,
    /// The style of the waves that the line shows, if any.
    waves: Option<DashStyle>,
}

impl Arm {
    /// The thicker of two arms, the darker of two as thick, and `self` of two alike.
    fn or_heavier(self, other: Self) -> Self {
        let lighter = other.thick < self.thick
            || other.thick == self.thick && darkness(other.color) >= darkness(self.color);
        if lighter { self } else { other }
    }
}

/// The line that covers the box of a crossing and whether a vertical line runs on through it, whose vertical arms are the line `up` of the row above and
/// the line `down` of the row below, and whose arms across are those on its left and right. The
/// vertical line runs on through the box where its two arms are as thick, in the color of the
/// upper one, and the line across where its two arms look the same.
///
/// - Without a line across, the upper arm covers the box.
/// - A line across covers the box of a vertical line that does not run on.
/// - Where both run on, the thicker one covers the box, the line across of two as thick.
/// - A vertical line that runs on alone covers the box, unless an arm across is as thick and
///   darker.
fn cover(up: Arm, down: Option<Arm>, across: [Option<Arm>; 2]) -> (Arm, Direction, bool) {
    let (horizontal, through) = match across {
        [Some(left), Some(right)] => (left.or_heavier(right), left == right),
        [Some(arm), None] | [None, Some(arm)] => (arm, false),
        [None, None] => return (up, Direction::Down, down.is_some()),
    };
    let runs_on = down.is_some_and(|down| down.thick == up.thick);
    let vertical_covers = if through {
        up.thick > horizontal.thick
    } else {
        up.thick != horizontal.thick || horizontal.or_heavier(up) == up
    };
    if runs_on && vertical_covers {
        (up, Direction::Down, true)
    } else {
        (horizontal, Direction::Across, false)
    }
}

/// Puts the box of each crossing below a line of `above` in place of the junctions `squares`
/// that lie in it, where the lines of the row are `horizontal` across and `vertical` down and
/// each of the lines that meet is the whole of its side without dashes. The box is as wide as
/// the vertical arm that counts. It is as high as the highest line that meets it, or runs down
/// to the end `band` of the row's top lines where the vertical line covers it: that band also
/// holds the lines that a merged cell leaves out.
pub(super) fn cover_crossings(
    (horizontal, vertical): (&[DrawnLine], &[DrawnLine]),
    (above, band): (&[LineAbove], Option<Length>),
    squares: &mut Vec<Junction>,
) {
    for (at, line) in above.iter().enumerate() {
        let top = line.at.y;
        let (left, right) = (line.at.x, line.at.x + line.width);
        let overlaps = |e: Edges<Length>| e.left < right && e.right > left;
        // Two lines of the row above that share the box are not one side of one line.
        let shared = above.iter().enumerate().any(|(other, o)| {
            other != at && o.at.y == top && o.at.x < right && o.at.x + o.width > left && o != line
        });
        let repeated = above.iter().take(at).any(|o| o == line);
        let below: Vec<&DrawnLine> = vertical
            .iter()
            .filter(|v| v.edges.top == top && overlaps(v.edges))
            .collect();
        if !line.whole || shared || repeated || below.len() > 1 || !below.iter().all(|v| whole(v)) {
            continue;
        }
        let up = Arm {
            thick: line.width,
            color: line.color,
            waves: line.waves,
        };
        let down = below.first().map(|v| Arm {
            thick: v.edges.width(),
            color: v.color,
            waves: v.waves(),
        });
        let (left, right) = match below.first() {
            Some(v) if v.edges.width() > line.width => (v.edges.left, v.edges.right),
            _ => (left, right),
        };
        let beside: Vec<&DrawnLine> = horizontal
            .iter()
            .filter(|h| h.edges.top == top && h.edges.left <= right && h.edges.right >= left)
            .collect();
        if !beside.iter().all(|h| whole(h)) {
            continue;
        }
        let arm = |reaches: &dyn Fn(Edges<Length>) -> bool| {
            beside
                .iter()
                .filter(|h| reaches(h.edges))
                .map(|h| Arm {
                    thick: h.edges.height(),
                    color: h.color,
                    waves: h.waves(),
                })
                .reduce(Arm::or_heavier)
        };
        let across = [arm(&|h| h.left < left), arm(&|h| h.right > right)];
        // One line that runs on past the lines across has no box of its own.
        if across == [None, None] && down.is_none_or(|down| down == up) {
            continue;
        }
        let lowest =
            |lines: &mut dyn Iterator<Item = &DrawnLine>| lines.map(|h| h.edges.bottom).max();
        let (covers, direction, runs_on) = cover(up, down, across);
        // Two lines of one wave style show the waves of the line down, unless it ends at a line
        // across that runs on.
        let crossed = down.is_some() || across.contains(&None);
        let direction = if crossed && (up.waves, up.color) == (covers.waves, covers.color) {
            Direction::Down
        } else {
            direction
        };
        let bottom = lowest(&mut beside.iter().copied())
            .or_else(|| lowest(&mut horizontal.iter().filter(|h| h.edges.top == top)))
            .max(band.filter(|_| runs_on));
        let Some(bottom) = bottom else { continue };
        let edges = Edges {
            left,
            top,
            right,
            bottom,
        };
        let inside = |b: Edges<Length>| {
            left <= b.left && b.right <= right && top <= b.top && b.bottom <= bottom
        };
        let count = squares
            .iter()
            .filter(|square| inside(square.edges))
            .map(|square| square.count)
            .max()
            .unwrap_or(1);
        squares.retain(|square| !inside(square.edges));
        squares.push(Junction {
            edges,
            color: covers.color,
            waves: covers.waves.map(|style| (style, direction)),
            count,
            sides: (None, None),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };
    const BLUE: Rgb = Rgb { r: 0, g: 0, b: 255 };
    const GRAY: Rgb = Rgb {
        r: 119,
        g: 119,
        b: 119,
    };

    fn arm(eighths: i64, color: Rgb) -> Arm {
        Arm {
            thick: Length::from_eighth_points(eighths).unwrap(),
            color,
            waves: None,
        }
    }

    #[test]
    fn covers_a_crossing_with_the_line_that_word_shows_there() {
        // Without a line across, as inside merged cells, the upper line covers the box.
        let (thick_red, thick_blue) = (arm(18, RED), arm(18, BLUE));
        let thin = arm(8, GRAY);
        let color = |up, down, across| cover(up, down, across).0.color;
        assert_eq!(color(thick_red, Some(thick_blue), [None, None]), RED);
        assert_eq!(color(thick_blue, Some(thick_red), [None, None]), BLUE);
        // A thick line that runs on down covers a thin one across, and the other way round.
        let across = [Some(thin); 2];
        assert_eq!(color(thick_red, Some(thick_blue), across), RED);
        assert_eq!(color(thin, Some(thin), [Some(thick_red); 2]), RED);
        // One that goes on thinner, or ends, does not run on.
        assert_eq!(color(thick_red, Some(thin), across), GRAY);
        assert_eq!(color(thick_red, None, across), GRAY);
        // Of two lines as thick that both run on, the one across covers the box.
        assert_eq!(
            color(thick_red, Some(thick_red), [Some(thick_blue); 2]),
            BLUE
        );
    }
}
