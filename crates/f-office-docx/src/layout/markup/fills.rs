//! The fills of the comments' ranges on the body's lines in a print with all markup
//! (**Comment fill**): which runs of a paragraph a comment's range holds, the part of each line
//! that the range fills, and the fills with their brackets on a page.

use std::collections::HashMap;
use std::rc::Rc;

use f_office_paint::stroke;
use f_office_paint::{FillRule, Group, GroupPlaces, Item, PathItem, Point, Rgb};
use f_office_units::Length;

use super::{CommentMarkup, LineEdges, Transform, fill, rgb};
use crate::body::{Paragraph, ParagraphId};
use crate::grid::DOT;
use crate::layout::Layout;
use crate::layout::decisions::BracketBar;
use crate::lines::{Line, Piece, is_trailing_space};
use crate::params::{
    BRACKET_LINE, BRACKET_SERIF_RUN, BRACKET_SERIF_START, CLOSING_BRACKET_GAP, OPENING_BRACKET_GAP,
};

/// The comments whose ranges hold each run of a paragraph, by the run's index in the
/// paragraph, in the order in which the ranges start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RangeRuns(Rc<[Vec<String>]>);

impl RangeRuns {
    /// The comments whose ranges hold the run of the index `run`.
    fn of(&self, run: u32) -> &[String] {
        usize::try_from(run)
            .ok()
            .and_then(|run| self.0.get(run))
            .map_or(&[], Vec::as_slice)
    }
}

/// The fill of a comment's range on one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LineFill {
    /// The comment's ID.
    id: String,
    /// The paragraph of the line.
    paragraph: ParagraphId,
    /// The line's index in its paragraph, from 0.
    line: usize,
    /// The page, from 0.
    page: usize,
    /// The left and right edges of the fill.
    across: (Length, Length),
    /// The right end of the range's glyphs on the line, with the spaces at the line's end that
    /// the fill leaves out.
    range_end: Length,
    /// The top and the bottom of the fill.
    down: (Length, Length),
    /// The bar of the line's brackets, which the range's brackets take.
    bracket: BracketBar,
}

impl LineFill {
    pub(super) fn key(&self) -> (String, ParagraphId, usize) {
        (self.id.clone(), self.paragraph, self.line)
    }
}

/// Pre-indexed comment-range fills grouped by page, with precomputed opening/closing bracket flags.
pub(super) struct FillIndex {
    by_page: Vec<Vec<usize>>,
    ends: Vec<(bool, bool)>,
}

impl FillIndex {
    pub(super) fn build(fills: &[LineFill], pages: usize) -> Self {
        let mut by_page = vec![Vec::new(); pages];
        let mut bounds: HashMap<&str, (usize, usize)> = HashMap::new();
        for (place, record) in fills.iter().enumerate() {
            if let Some(slot) = by_page.get_mut(record.page) {
                slot.push(place);
            }
            bounds
                .entry(record.id.as_str())
                .and_modify(|(_, last)| *last = place)
                .or_insert((place, place));
        }
        let ends = fills
            .iter()
            .enumerate()
            .map(|(place, record)| {
                let (first, last) = bounds
                    .get(record.id.as_str())
                    .copied()
                    .unwrap_or((place, place));
                (first == place, last == place)
            })
            .collect();
        Self { by_page, ends }
    }
}

impl CommentMarkup<'_> {
    /// Records the comments whose ranges hold the runs of the paragraph `paragraph`, of the
    /// comments that the comments part has. A paragraph's ranges follow from its runs alone, so a
    /// later record of the same paragraph replaces the earlier one with the same ranges.
    fn note_ranges(&mut self, paragraph: &Paragraph) {
        let runs: Vec<Vec<String>> = paragraph
            .runs
            .iter()
            .map(|run| {
                run.comments
                    .iter()
                    .filter(|id| self.comments.by_id.contains_key(id.as_str()))
                    .cloned()
                    .collect()
            })
            .collect();
        if runs.iter().all(Vec::is_empty) {
            self.ranges.remove(&paragraph.id);
        } else {
            self.ranges.insert(paragraph.id, RangeRuns(Rc::from(runs)));
        }
    }

    /// Records the fills of the comments' ranges on the line `index`, from 0, of the paragraph
    /// `paragraph`, whose places on the page `page` are `edges`. A range fills its line from the
    /// left edge of its first glyph on the line to the right edge of its last, with what lies
    /// between them, and leaves out the spaces at the line's end where the fill does not reach
    /// over them. A range that holds no glyph of the line fills none of it.
    pub(super) fn note_fills(
        &mut self,
        line: &Line,
        (paragraph, index): (ParagraphId, usize),
        (page, edges): (usize, &LineEdges<'_>),
    ) {
        let (Some(ranges), Some(bracket)) = (self.ranges.get(&paragraph).cloned(), edges.bracket)
        else {
            return;
        };
        let ((top, bottom), over_end_spaces) = edges.fill;
        // The pieces after the last one that holds text: a glyph that is not a space at the
        // line's end, or a piece with room. A mark without room after the end spaces, such as
        // the anchor of a comment's reference at a paragraph's end, keeps them at the end.
        let text_end = line
            .placed
            .iter()
            .rposition(|placed| {
                !is_trailing_space(&placed.piece)
                    && (matches!(placed.piece, Piece::Glyph(_)) || placed.advance > Length::ZERO)
            })
            .map_or(0, |last| last + 1);
        let reach = if over_end_spaces {
            line.placed.len()
        } else {
            text_end
        };
        let mut spans: Vec<(&str, usize, usize)> = Vec::new();
        for (own, placed) in line.placed.iter().take(reach).enumerate() {
            let Piece::Glyph(glyph) = &placed.piece else {
                continue;
            };
            let Some(run) = glyph.place.run else {
                continue;
            };
            for id in ranges.of(run) {
                match spans.iter_mut().find(|(other, ..)| other == id) {
                    Some((_, _, last)) => *last = own,
                    None => spans.push((id, own, own)),
                }
            }
        }
        for (id, first, last) in spans {
            let pieces = (first..=last).filter_map(|own| edges.piece(own));
            let Some(across) = pieces.reduce(|(left, right), (l, r)| (left.min(l), right.max(r)))
            else {
                continue;
            };
            // The range's last glyph on the line, also a space at the line's end that the fill
            // leaves out.
            let end = line
                .placed
                .iter()
                .enumerate()
                .skip(last + 1)
                .rfind(|(_, placed)| match &placed.piece {
                    Piece::Glyph(glyph) => glyph
                        .place
                        .run
                        .is_some_and(|run| ranges.of(run).iter().any(|other| other == id)),
                    _ => false,
                })
                .map_or(last, |(own, _)| own);
            let range_end = (first..=end)
                .filter_map(|own| edges.piece(own))
                .map(|(_, right)| right)
                .fold(across.1, Length::max);
            let record = LineFill {
                id: id.to_owned(),
                paragraph,
                line: index,
                page,
                across,
                range_end,
                down: (top, bottom),
                bracket,
            };
            self.line_fill(record);
        }
    }

    /// Records a comment's fill on a line. A later record of the same comment on the same line
    /// comes from laying the same line out again, as a table does after it measures its rows,
    /// and replaces the earlier one.
    fn line_fill(&mut self, record: LineFill) {
        let key = record.key();
        if let Some(old) = self
            .fill_slots
            .get(&key)
            .copied()
            .and_then(|slot| self.fills.get_mut(slot))
        {
            *old = record;
        } else {
            self.fill_slots.insert(key, self.fills.len());
            self.fills.push(record);
        }
    }
}

impl Layout<'_> {
    /// Records the comments whose ranges hold the runs of a body paragraph, where the pages
    /// print all markup.
    pub(in crate::layout) fn note_comment_ranges(&mut self, paragraph: &Paragraph) {
        let ranges = paragraph.runs.iter().any(|run| !run.comments.is_empty());
        if !ranges
            || self.story.is_some()
            || self.context.markup_mode != crate::revisions::MarkupMode::AllMarkup
        {
            return;
        }
        self.comment_markup.note_ranges(paragraph);
    }

    /// The fills of the comments' ranges on the page `page`, in the colors of their authors:
    /// each fill, with a bracket at the left of a range's first fill and at the right of its
    /// last, whose bar its line gives. `t` lays the page on its paper, or is none where the page
    /// is printed at its own size.
    pub(super) fn fill_items(
        &self,
        index: &FillIndex,
        page: usize,
        t: Option<Transform>,
    ) -> Vec<Item> {
        let fills = &self.comment_markup.fills;
        let Some(places) = index.by_page.get(page) else {
            return Vec::new();
        };
        let line = t.map_or(BRACKET_LINE, |t| t.page_len(BRACKET_LINE));
        let mut items = Vec::new();
        for &place in places {
            let Some(record) = fills.get(place) else {
                continue;
            };
            let colors = self.context.authors.comment_markup(&record.id);
            let (left, right) = record.across;
            let (top, bottom) = record.down;
            items.push(fill(
                (left, top, right - left, bottom - top),
                rgb(colors.fill),
            ));
            let color = rgb(colors.line);
            let (is_first, is_last) = index.ends.get(place).copied().unwrap_or((false, false));
            if is_first {
                let edges = (left, left);
                items.extend(bracket(record.bracket, (Side::Opening, edges), line, color));
            }
            if is_last {
                let edges = (right, record.range_end);
                items.extend(bracket(record.bracket, (Side::Closing, edges), line, color));
            }
        }
        items
    }
}

/// The end of a comment's range that a bracket marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    /// The start, at the left of the range's first fill.
    Opening,
    /// The end, at the right of the range's last fill or of its last glyph.
    Closing,
}

impl Side {
    /// The length `length` across toward the range from this side's bracket.
    fn toward(self, length: Length) -> Length {
        match self {
            Self::Opening => length,
            Self::Closing => -length,
        }
    }
}

/// The items of a bracket with the bar `bar` on the side `side` of a range whose fill's edge on
/// that side lies at the first of `edges`, and whose glyphs end there at the second, with the
/// spaces at the line's end that the fill leaves out, in `color`, on a page where a line of the
/// paper is `line` wide.
///
/// A bar over the line's box is one dot wide inside the fill's edge. A pixel bar lies outside
/// the range's glyphs, and the bar and its two serifs are straight strokes `line` wide with
/// square ends, the
/// bar's from its top to its bottom. The middle of each serif runs `BRACKET_SERIF_RUN` across
/// into the range and as far up from the top of the bar's middle or down from its bottom: the
/// top serif's middle starts `BRACKET_SERIF_START` above the bar's middle, and the bottom
/// serif's as far below it and toward the range. The three strokes are a group whose points
/// the PDF writer moves as it moves a filled rectangle's edges, as it moves the fill's.
fn bracket(
    bar: BracketBar,
    (side, (fill_edge, range_edge)): (Side, (Length, Length)),
    line: Length,
    color: Rgb,
) -> Vec<Item> {
    match bar {
        BracketBar::LineBoxDot { top, bottom } => {
            let dot = Length::from_units(DOT);
            let left = match side {
                Side::Opening => fill_edge,
                Side::Closing => fill_edge - dot,
            };
            vec![fill((left, top, dot, bottom - top), color)]
        }
        BracketBar::PixelBar { top, bottom } => {
            let left = match side {
                Side::Opening => range_edge - OPENING_BRACKET_GAP,
                Side::Closing => range_edge + CLOSING_BRACKET_GAP,
            };
            let half = line.div_round(2);
            let middle = left + half;
            // The ends of the bar's middle line, half a line inside its drawn ends.
            let (middle_top, middle_bottom) = (top + half, bottom - half);
            let top_start = Point {
                x: middle,
                y: middle_top - BRACKET_SERIF_START,
            };
            let bottom_start = Point {
                x: middle + side.toward(BRACKET_SERIF_START),
                y: middle_bottom + BRACKET_SERIF_START,
            };
            let serif = |start: Point, down: Length| {
                let end = Point {
                    x: start.x + side.toward(BRACKET_SERIF_RUN),
                    y: start.y + down,
                };
                (start, end)
            };
            let bar = (
                Point {
                    x: middle,
                    y: middle_top,
                },
                Point {
                    x: middle,
                    y: middle_bottom,
                },
            );
            let strokes = [
                bar,
                serif(top_start, -BRACKET_SERIF_RUN),
                serif(bottom_start, BRACKET_SERIF_RUN),
            ]
            .into_iter()
            .filter_map(|(start, end)| {
                stroke::piece(start, end, half).map(|commands| {
                    Item::Path(PathItem {
                        commands: commands.to_vec(),
                        color,
                        fill_rule: FillRule::NonZero,
                    })
                })
            })
            .collect();
            vec![Item::Group(Group {
                items: strokes,
                clip: None,
                places: GroupPlaces::Points,
                opacity: f_office_paint::Opacity::FULL,
            })]
        }
    }
}

#[cfg(test)]
mod tests;
