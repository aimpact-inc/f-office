//! The dashes of border lines: how a line of a dash style of `ST_Border` is drawn as its dashes
//! along its length, for the lines of tables, of paragraph borders and of page borders. The
//! dashes of `dashSmallGap`, which a target draws only where it fixes them to the page, repeat
//! from the page's left or top edge; those of the other styles from each piece's start. A piece
//! drawn as its dashes is one group of them under the piece's box, which the PDF writer places
//! as its target's writer does (`f_office_paint::GroupPlaces::Dashes`).

use f_office_paint::{FillRule, Group, GroupClip, GroupPlaces, Item, PathItem, Rect, Rgb};
use f_office_units::{Edges, Length};

use crate::params::MAX_DASHED_PAGE_ITEMS;
use crate::props::DashStyle;

pub(in crate::layout) mod waves;

/// The way that a border line runs: across the page, as a horizontal line does, or down it,
/// as a vertical line does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum Direction {
    Across,
    Down,
}

impl Direction {
    /// The way that the line with the edges `b` runs: across when it is wider than high.
    pub(in crate::layout) fn of(b: Edges<Length>) -> Self {
        if b.width() > b.height() {
            Self::Across
        } else {
            Self::Down
        }
    }

    /// The other way.
    pub(in crate::layout) const fn turned(self) -> Self {
        match self {
            Self::Across => Self::Down,
            Self::Down => Self::Across,
        }
    }
}

/// The start and the end of the box `b` in `direction`: its left and right edges across, its
/// top and bottom down.
pub(in crate::layout) fn span(b: Edges<Length>, direction: Direction) -> (Length, Length) {
    match direction {
        Direction::Across => (b.left, b.right),
        Direction::Down => (b.top, b.bottom),
    }
}

/// The part of the line `b` that runs in `direction` from `a` to `z` along its length.
pub(in crate::layout) fn along(
    b: Edges<Length>,
    (a, z): (Length, Length),
    direction: Direction,
) -> Edges<Length> {
    match direction {
        Direction::Across => Edges {
            left: a,
            right: z,
            ..b
        },
        Direction::Down => Edges {
            top: a,
            bottom: z,
            ..b
        },
    }
}

/// The item that draws the piece `b` of a line of the dash style `dash` that runs in
/// `direction`, in `color`, on a page whose body holds `held` items before it: a group of the
/// piece's dashes under the piece's box ([`Group::of_dashes`]), or the piece whole, one filled
/// rectangle, when it has no dash style or no width, or when its dashes would take the page
/// beyond [`MAX_DASHED_PAGE_ITEMS`] items. A piece of a wave's style is one path of its waves or
/// strokes under the piece's box ([`waves::outlines`]), which the writer places point by point
/// ([`GroupPlaces::Points`]). Says whether the limit made the piece whole.
pub(in crate::layout) fn drawn_piece(
    b: Edges<Length>,
    (dash, color): (Option<DashStyle>, Rgb),
    direction: Direction,
    held: usize,
) -> (Item, bool) {
    let rect = |edges: Edges<Length>| {
        Item::Rect(Rect {
            x: edges.left,
            y: edges.top,
            width: edges.width(),
            height: edges.height(),
            color,
        })
    };
    let (_, _, width) = along_and_across(b, direction);
    match dash {
        Some(_) if width <= Length::ZERO => (rect(b), false),
        Some(DashStyle::Pieces(style))
            if held.saturating_add(waves::count(b, style, direction)) <= MAX_DASHED_PAGE_ITEMS =>
        {
            let waves = Item::Path(PathItem {
                commands: waves::outlines(b, style, direction),
                color,
                fill_rule: FillRule::NonZero,
            });
            let clip = GroupClip::rect(b.left, b.top, b.width(), b.height());
            let group = Group {
                places: GroupPlaces::Points,
                ..Group::of_page(vec![waves], clip)
            };
            (Item::Group(group), false)
        }
        Some(DashStyle::Pieces(_)) => (rect(b), true),
        Some(dash)
            if held.saturating_add(dash_count(b, dash, direction)) <= MAX_DASHED_PAGE_ITEMS =>
        {
            let items = dashes(b, dash, direction).into_iter().map(rect).collect();
            let line = [b.left, b.top, b.width(), b.height()];
            let across = direction == Direction::Across;
            (Item::Group(Group::of_dashes(items, line, across)), false)
        }
        Some(_) => (rect(b), true),
        None => (rect(b), false),
    }
}

/// The start and the end of the piece `b` along its line, which runs in `direction`, and the
/// line's width across it.
fn along_and_across(b: Edges<Length>, direction: Direction) -> (Length, Length, Length) {
    let (start, end) = span(b, direction);
    let width = match direction {
        Direction::Across => b.height(),
        Direction::Down => b.width(),
    };
    (start, end, width)
}

/// Whether the dashes of `dash` repeat from the page's edge rather than from each piece's start:
/// those of `dashSmallGap`, which a target draws as dashes only where it fixes them to the page
/// (`SmallGapBorders::PageDashes`).
const fn fixed_to_page(dash: DashStyle) -> bool {
    matches!(dash, DashStyle::SmallGap)
}

/// Whether a paragraph border's line across of the dashes `dash` has a square at each end, as
/// long as the line is wide and drawn whole, with its dashes between them: a line of
/// `dashSmallGap`, whose dashes are fixed to the page.
pub(in crate::layout) fn squares_at_ends(dash: Option<DashStyle>) -> bool {
    dash.is_some_and(fixed_to_page)
}

/// The piece of a line that `item` draws, as one filled rectangle in its color: the item where
/// it is a filled rectangle, and the piece's box in the color of its dashes where it is a group
/// of a piece's dashes or of its waves ([`drawn_piece`]). `None` for any other item.
pub(in crate::layout) fn drawn_line(item: &Item) -> Option<Rect> {
    match item {
        Item::Rect(rect) => Some(rect.clone()),
        Item::Group(group)
            if matches!(
                group.places,
                GroupPlaces::Dashes { .. } | GroupPlaces::Points
            ) =>
        {
            let edges = group.clip.as_ref()?.bounds()?;
            let color = group.items.iter().find_map(|item| match item {
                Item::Rect(rect) => Some(rect.color),
                Item::Path(path) => Some(path.color),
                _ => None,
            })?;
            Some(Rect {
                x: edges.left,
                y: edges.top,
                width: edges.width(),
                height: edges.height(),
                color,
            })
        }
        _ => None,
    }
}

/// At least as many dashes as [`dashes`] gives the piece `b` of a line of the dash style
/// `dash`: the dashes of each repeat of the style's pattern that the piece reaches into, of the
/// repeat that [`dashes`] lays past its end, and of one repeat more where the pattern is fixed
/// to the page.
fn dash_count(b: Edges<Length>, dash: DashStyle, direction: Direction) -> usize {
    let (start, end, width) = along_and_across(b, direction);
    let pattern = dash.pattern();
    let widths: i64 = pattern.iter().sum();
    let repeat = width.units().saturating_mul(widths);
    if repeat <= 0 {
        return 1;
    }
    let repeats = (end - start).units().max(0) / repeat + 2 + i64::from(fixed_to_page(dash));
    usize::try_from(repeats)
        .unwrap_or(usize::MAX)
        .saturating_mul(pattern.len().div_ceil(2))
}

/// Where the pattern of the dash style `dash` starts for a piece that starts at `start` along a
/// line `width` wide: at `start`, or, for a pattern fixed to the page ([`fixed_to_page`]), at the
/// last start of a repeat at or before `start`, the repeats laid end to end from the page's left
/// or top edge.
fn pattern_start(dash: DashStyle, start: Length, width: Length) -> Length {
    let repeat = width.units().saturating_mul(dash.pattern().iter().sum());
    if fixed_to_page(dash) && repeat > 0 {
        start - Length::from_units(start.units().rem_euclid(repeat))
    } else {
        start
    }
}

/// The dashes of the piece `b` of a line of the dash style `dash`, whose width across is
/// positive: each dash and each gap the number of the line's widths across that the style's
/// pattern gives, from a dash where the pattern starts ([`pattern_start`]), at the piece's left
/// end, or its top end for a piece that runs down, or for a pattern fixed to the page at or
/// before it; each dash cut at the piece's start. The dashes go on for one repeat of the
/// pattern past the piece's end, uncut, so that the PDF writer can cut them where it places the
/// piece's end; until then the clip of the piece's box cuts them ([`drawn_piece`]).
fn dashes(b: Edges<Length>, dash: DashStyle, direction: Direction) -> Vec<Edges<Length>> {
    let (start, end, width) = along_and_across(b, direction);
    let repeat = width * dash.pattern().iter().sum::<i64>();
    let mut out = Vec::new();
    let mut at = pattern_start(dash, start, width);
    // The pattern alternates a dash and a gap, from a dash.
    for (index, widths) in dash.pattern().iter().cycle().enumerate() {
        if at >= end + repeat {
            break;
        }
        let next = at + width * *widths;
        let from = at.max(start);
        if index % 2 == 0 && from < next {
            out.push(along(b, (from, next), direction));
        }
        at = next;
    }
    out
}

#[cfg(test)]
mod tests;
