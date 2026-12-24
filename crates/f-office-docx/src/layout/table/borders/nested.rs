//! The box where sides of several lines that draw the same lines meet: each line turns there
//! and meets the line of the other side at the same depth.

use f_office_paint::Rgb;
use f_office_units::{Edges, Length};

use super::crossings::Band;

/// A rectangle and its color.
type Piece = (Edges<Length>, Rgb);

/// The depths that [`claims`] gives for each line of a side.
type Claims = Vec<[Option<usize>; 2]>;

/// For each of `count` lines of a side, counted from its first end, the depth of the line
/// from each end of the side whose quarter claims it: from the first end where `first` is set
/// and the line lies nearer to that end, from the last end likewise, and the middle line of an
/// odd count from both.
fn claims(count: usize, first: bool, last: bool) -> Claims {
    (0..count)
        .map(|index| {
            let (from_first, from_last) = (index + 1, count - index);
            let to_first = first && (!last || from_first <= from_last);
            let to_last = last && (!first || from_last <= from_first);
            [to_first.then_some(from_first), to_last.then_some(from_last)]
        })
        .collect()
}

/// The pieces, in their drawing order, of a box `edges` where sides that draw the same lines
/// meet: the arms `across` from the left and from the right with their lines from the top, and
/// the arms `down` from above and from below with their lines from the left. Each quarter
/// between an arm across and an arm down claims the lines of those arms that lie nearer to it
/// ([`claims`]), and in a quarter the two lines of the same depth from its corner meet: the line
/// across runs from its arm to the far edge of the line down, and the line down from its arm to
/// the far edge of the line across. A line that meets none in an arm runs on through the box,
/// and a side draws nothing on the side of an arm that it lacks.
///
/// Where lines of two colors meet, as those of a 3-D style do, the line across is drawn over
/// the line down, but the line down over it in the lower left quarter of a box of three arms or
/// four.
pub(super) fn nested(
    across: &[Option<Vec<Band>>; 2],
    down: &[Option<Vec<Band>>; 2],
    edges: Edges<Length>,
) -> Vec<Piece> {
    let count = |side: &[Option<Vec<Band>>; 2]| side.iter().flatten().map(Vec::len).max();
    let (rows, columns) = (count(across).unwrap_or(0), count(down).unwrap_or(0));
    let quarter = |a: usize, d: usize| {
        across.get(a).is_some_and(Option::is_some) && down.get(d).is_some_and(Option::is_some)
    };
    // For each arm across, the depths of each row from the top and the bottom end; for each
    // arm down, those of each column from the left and the right end.
    let row_claims = [0, 1].map(|a| claims(rows, quarter(a, 0), quarter(a, 1)));
    let column_claims = [0, 1].map(|d| claims(columns, quarter(0, d), quarter(1, d)));
    // The lines of the arms `sides` of the other side that a line meets in its arm `arm`, given
    // the line's depths `own` for that arm and the other side's depths `others` by its arm.
    let met = |own: &[Option<usize>; 2],
               (others, sides): (&[Claims; 2], &[Option<Vec<Band>>; 2]),
               arm: usize| {
        (0..2)
            .filter_map(|end| {
                let depth = (*own.get(end)?)?;
                let index = others
                    .get(end)?
                    .iter()
                    .position(|depths| depths.get(arm) == Some(&Some(depth)))?;
                sides.get(end)?.as_ref()?.get(index).map(|band| band.0)
            })
            .collect::<Vec<_>>()
    };
    // The span of a line from its arm `arm` to the far edge of the lines that it meets.
    let reach = |arm: usize, met: Vec<(Length, Length)>, (start, end): (Length, Length)| {
        if arm == 0 {
            (start, met.iter().map(|band| band.1).max().unwrap_or(end))
        } else {
            (met.iter().map(|band| band.0).min().unwrap_or(start), end)
        }
    };
    let branches = (across.iter().chain(down)).flatten().count() > 2;
    let (mut under, mut over) = (Vec::new(), Vec::new());
    for (arm, (bands, claimed)) in down.iter().zip(&column_claims).enumerate() {
        for (&((left, right), color), own) in bands.iter().flatten().zip(claimed) {
            let partners = met(own, (&row_claims, across), arm);
            let (top, bottom) = reach(arm, partners, (edges.top, edges.bottom));
            let piece = (
                Edges {
                    left,
                    top,
                    right,
                    bottom,
                },
                color,
            );
            let lower_left = arm == 1 && own.first().is_some_and(Option::is_some);
            if branches && lower_left {
                over.push(piece);
            } else {
                under.push(piece);
            }
        }
    }
    for (arm, (bands, claimed)) in across.iter().zip(&row_claims).enumerate() {
        for (&((top, bottom), color), own) in bands.iter().flatten().zip(claimed) {
            let partners = met(own, (&column_claims, down), arm);
            let (left, right) = reach(arm, partners, (edges.left, edges.right));
            under.push((
                Edges {
                    left,
                    top,
                    right,
                    bottom,
                },
                color,
            ));
        }
    }
    under.extend(over);
    under
}
