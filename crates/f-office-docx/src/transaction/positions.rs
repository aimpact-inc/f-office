//! Where each place of the text of a version lies after a transaction (**Position map**): the
//! steps of the transaction in order, each a replacement of text in a paragraph or a move of
//! the text of a paragraph from a byte on into another paragraph.

use f_office_xml::NodeKey;

use super::{EditPosition, EditRange};
use crate::text_source::Affinity;

/// Where each place of the text of the version before a transaction lies in the version after
/// it (**Position map**).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PositionMap {
    steps: Vec<Step>,
}

/// One step of a transaction, as it moves the places of the text.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    /// The bytes `start..end` of the text of `paragraph` gave way to `inserted` bytes.
    Text {
        paragraph: NodeKey,
        start: usize,
        end: usize,
        inserted: usize,
    },
    /// The text of `paragraph` from the byte `from` on moved into `to`, to start at its byte
    /// `at`. A place at `from` on the side before it stays when `keeps_before`, as the end of
    /// the paragraph that a split ends.
    Move {
        paragraph: NodeKey,
        from: usize,
        to: NodeKey,
        at: usize,
        keeps_before: bool,
    },
}

impl PositionMap {
    /// The place in the version after the transaction of the place `position` of the version
    /// before it.
    #[must_use]
    pub fn map(&self, position: EditPosition) -> EditPosition {
        self.steps
            .iter()
            .fold(position, |position, step| step.map(position))
    }

    /// The range in the version after the transaction of the range `range` of the version
    /// before it.
    #[must_use]
    pub fn map_range(&self, range: EditRange) -> EditRange {
        EditRange::new(self.map(range.start), self.map(range.end))
    }

    /// Records that the bytes `start..end` of the text of `paragraph` gave way to `inserted`
    /// bytes.
    pub(super) fn replaced(
        &mut self,
        paragraph: NodeKey,
        range: std::ops::Range<usize>,
        inserted: usize,
    ) {
        if range.is_empty() && inserted == 0 {
            return;
        }
        self.steps.push(Step::Text {
            paragraph,
            start: range.start,
            end: range.end,
            inserted,
        });
    }

    /// Records that the text of `paragraph` from the byte `from` on moved into `to` at its byte
    /// `at`; a place at `from` on the side before it stays when `keeps_before`.
    pub(super) fn moved(
        &mut self,
        (paragraph, from): (NodeKey, usize),
        (to, at): (NodeKey, usize),
        keeps_before: bool,
    ) {
        self.steps.push(Step::Move {
            paragraph,
            from,
            to,
            at,
            keeps_before,
        });
    }

    /// Adds the steps of `later`, a transaction after this one.
    pub(super) fn then(&mut self, later: &Self) {
        self.steps.extend(later.steps.iter().cloned());
    }

    /// The map that undoes this one, as far as the steps can be undone: a replaced text maps
    /// back to the span that it replaced, and a move back to where it came from.
    #[must_use]
    pub(super) fn inverse(&self) -> Self {
        Self {
            steps: self.steps.iter().rev().map(Step::inverse).collect(),
        }
    }
}

impl Step {
    fn map(&self, position: EditPosition) -> EditPosition {
        match *self {
            Self::Text {
                paragraph,
                start,
                end,
                inserted,
            } if position.paragraph == paragraph => EditPosition {
                offset: replaced_offset(position, start..end, inserted),
                ..position
            },
            Self::Move {
                paragraph,
                from,
                to,
                at,
                keeps_before,
            } if position.paragraph == paragraph && moves(position, from, keeps_before) => {
                EditPosition {
                    paragraph: to,
                    offset: position.offset - from + at,
                    ..position
                }
            }
            Self::Text { .. } | Self::Move { .. } => position,
        }
    }

    fn inverse(&self) -> Self {
        match *self {
            Self::Text {
                paragraph,
                start,
                end,
                inserted,
            } => Self::Text {
                paragraph,
                start,
                end: start + inserted,
                inserted: end - start,
            },
            Self::Move {
                paragraph,
                from,
                to,
                at,
                keeps_before,
            } => Self::Move {
                paragraph: to,
                from: at,
                to: paragraph,
                at: from,
                keeps_before: !keeps_before,
            },
        }
    }
}

/// The byte where the place `position` lies once the bytes `range` gave way to `inserted`
/// bytes: a place before the range stays, a place after it moves with the text after it, and a
/// place inside it goes to the side of the new text that its affinity takes.
fn replaced_offset(
    position: EditPosition,
    range: std::ops::Range<usize>,
    inserted: usize,
) -> usize {
    let offset = position.offset;
    if offset < range.start || (offset == range.start && offset < range.end) {
        return offset;
    }
    if offset > range.end || (offset == range.end && range.start < range.end) {
        return offset - range.len() + inserted;
    }
    match position.affinity {
        Affinity::Before => range.start,
        Affinity::After => range.start + inserted,
    }
}

/// Whether a place moves with the text from the byte `from` on.
fn moves(position: EditPosition, from: usize, keeps_before: bool) -> bool {
    position.offset > from
        || (position.offset == from && !(keeps_before && position.affinity == Affinity::Before))
}
