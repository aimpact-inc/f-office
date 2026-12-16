//! The ranges of a paragraph's text: the text of its `w:t` elements, the elements between them
//! that a range may not cross, and the new `w:t` elements of the operations on the ranges.

use std::ops::Range;

use f_office_xml::{Document, NodeId};

use super::build::{prefix, text_element};
use super::tree::Tree;
use super::{PatchError, PatchFault, TextFault, TextShape};
use crate::text_source::{Changes, element_name};
use crate::transaction::lower::rewrite::Rewrite;

/// The text of a paragraph of the part as read, as the replaces see it.
pub(super) type Walk = crate::text_source::Walk<NodeId>;

/// One `w:t` element of a paragraph of the part as read.
pub(super) type Piece = crate::text_source::Piece<NodeId>;

/// The walk of the paragraph `paragraph` of the part as read, whose text is its text with its
/// tracked changes accepted.
pub(super) fn walk(main: &Tree<'_>, paragraph: NodeId) -> Walk {
    Walk::of(
        main.doc,
        paragraph,
        main.preserve_space(paragraph),
        Changes::Accepted,
    )
}

impl Walk {
    /// The range of the one match of `find`.
    pub(super) fn find(&self, find: &str) -> Result<Range<usize>, PatchFault> {
        let starts: Vec<usize> = self.text.match_indices(find).map(|(at, _)| at).collect();
        match starts.as_slice() {
            [] if self.equations => Err(PatchFault::Text(TextFault::NotFoundOutsideEquations)),
            [] => Err(PatchFault::Text(TextFault::NotFound)),
            [start] => Ok(*start..start + find.len()),
            more => Err(PatchFault::Text(TextFault::Ambiguous { count: more.len() })),
        }
    }

    /// Checks that the match `range` crosses no stop and no container's edge.
    pub(super) fn check(&self, range: &Range<usize>, doc: &Document) -> Result<(), PatchFault> {
        let crossed = self.stops.iter().find(|stop| {
            if stop.width == 0 {
                range.start < stop.at && stop.at < range.end
            } else {
                range.start <= stop.at && stop.at < range.end
            }
        });
        if let Some(stop) = crossed {
            return Err(PatchFault::Text(TextFault::CrossesElement {
                element: stop.element,
            }));
        }
        let mut touched = self.touched(range);
        let Some(first) = touched.next() else {
            return Ok(());
        };
        for piece in touched {
            if piece.containers != first.containers {
                let edge = first
                    .containers
                    .iter()
                    .zip(&piece.containers)
                    .find(|(a, b)| a != b)
                    .map(|(a, _)| *a)
                    .or_else(|| first.containers.last().copied())
                    .or_else(|| piece.containers.last().copied());
                let element = edge
                    .and_then(|node| doc.element(node))
                    .map_or("w:hyperlink", |element| element_name(element.name.local));
                return Err(PatchFault::Text(TextFault::CrossesEdge { element }));
            }
        }
        Ok(())
    }

    /// The index of the first piece whose text the match `range` touches.
    pub(super) fn first_touched(&self, range: &Range<usize>) -> Option<usize> {
        self.pieces.iter().position(|piece| touches(piece, range))
    }

    /// The index of the last piece whose text the match `range` touches.
    pub(super) fn last_touched(&self, range: &Range<usize>) -> Option<usize> {
        self.pieces.iter().rposition(|piece| touches(piece, range))
    }

    /// The pieces whose text the match `range` touches.
    fn touched<'w>(&'w self, range: &'w Range<usize>) -> impl Iterator<Item = &'w Piece> + 'w {
        self.pieces
            .iter()
            .filter(move |piece| touches(piece, range))
    }
}

/// Whether the match `range` touches the text of `piece`.
fn touches(piece: &Piece, range: &Range<usize>) -> bool {
    piece.start < range.end && range.start < piece.start + piece.elem.text.len()
}

/// One end of the match of a find value: the `w:t` element, the offset in its trimmed raw text in
/// bytes, and the length of its trimmed raw text.
#[derive(Clone, Copy, Debug)]
pub(super) struct MatchEnd {
    pub(super) node: NodeId,
    pub(super) offset: usize,
    pub(super) length: usize,
}

/// The start and the end of the one match of `find` in the text of the paragraph
/// `paragraph`, which crosses no element without text and no edge of a container, as a replace
/// finds it.
pub(super) fn match_ends(
    main: &Tree<'_>,
    paragraph: NodeId,
    find: &str,
) -> Result<(MatchEnd, MatchEnd), PatchFault> {
    if find.is_empty() {
        return Err(PatchFault::Text(TextFault::Empty));
    }
    let walk = walk(main, paragraph);
    let range = walk.find(find)?;
    walk.check(&range, main.doc)?;
    let mut touched = walk.touched(&range);
    let first = touched
        .next()
        .ok_or(PatchFault::Text(TextFault::NotFound))?;
    let last = touched.last().unwrap_or(first);
    let end = |piece: &Piece, at: usize| MatchEnd {
        node: piece.node,
        offset: piece.elem.raw_offset(at - piece.start),
        length: piece.elem.trimmed.len(),
    };
    Ok((end(first, range.start), end(last, range.end)))
}

/// Checks that `text` holds no character that a `w:t` cannot hold: no control character but
/// a tab when `tabs` holds, and no character that XML 1.0 does not allow.
pub(super) fn check_characters(text: &str, tabs: bool) -> Result<(), PatchFault> {
    match text
        .chars()
        .find(|&c| (c.is_control() && !(tabs && c == '\t')) || matches!(c, '\u{FFFE}' | '\u{FFFF}'))
    {
        Some(c) => Err(PatchFault::BadCharacter(c)),
        None => Ok(()),
    }
}

/// One operation on a range of a paragraph's text: the index of its operation, the text of the
/// range and the change.
pub(super) struct TextCut<'o> {
    pub(super) edit: usize,
    pub(super) text: &'o str,
    pub(super) change: TextShape<'o>,
}

/// A cut where it stands in the paragraph's text: the range that it replaces (empty for an
/// addition), the index of the first and last touched pieces, the tie-breaking order at one point,
/// its operation index, and its new text.
pub(super) struct Placed<'o> {
    pub(super) range: Range<usize>,
    pub(super) piece: usize,
    pub(super) last_piece: usize,
    pub(super) order: u8,
    pub(super) edit: usize,
    pub(super) with: &'o str,
}

/// Validates and places `cuts` against `walk`, checking stops, containers, and overlaps.
pub(super) fn place_cuts<'o>(
    walk: &Walk,
    doc: &Document,
    cuts: &[TextCut<'o>],
) -> Result<Vec<Placed<'o>>, PatchError> {
    let mut placed: Vec<Placed<'o>> = Vec::new();
    for cut in cuts {
        let range = walk.find(cut.text).map_err(super::at_edit(cut.edit))?;
        walk.check(&range, doc).map_err(super::at_edit(cut.edit))?;
        let first = walk.first_touched(&range);
        let last = walk.last_touched(&range);
        let (range, piece, last_piece, order, with) = match cut.change {
            TextShape::Replace(with) => (range, first, last, 2, with),
            TextShape::Remove => (range, first, last, 2, ""),
            TextShape::Before(with) => (range.start..range.start, first, first, 1, with),
            TextShape::After(with) => (range.end..range.end, last, last, 0, with),
        };
        let piece = piece
            .ok_or(PatchFault::Text(TextFault::NotFound))
            .map_err(super::at_edit(cut.edit))?;
        let last_piece = last_piece.unwrap_or(piece);
        let clash = placed.iter().find(|other| {
            let overlap = other.range.start < range.end && range.start < other.range.end;
            let inside =
                |outer: &Range<usize>, point: usize| outer.start < point && point < outer.end;
            overlap
                || (range.is_empty() && inside(&other.range, range.start))
                || (other.range.is_empty() && inside(&range, other.range.start))
        });
        if let Some(other) = clash {
            return Err(PatchError {
                edit: Some(cut.edit),
                fault: PatchFault::Overlap { other: other.edit },
            });
        }
        placed.push(Placed {
            range,
            piece,
            last_piece,
            order,
            edit: cut.edit,
            with,
        });
    }
    placed.sort_by_key(|cut| (cut.range.start, cut.order, cut.edit));
    Ok(placed)
}

/// The rewrites of the operations `cuts` on ranges of the text of the paragraph `paragraph`:
/// each range's `w:t` elements written again with the new text in the `w:t` where the range
/// starts, or for an addition after a range, where it ends.
pub(super) fn rewrites(
    main: &Tree<'_>,
    paragraph: NodeId,
    cuts: &[TextCut<'_>],
) -> Result<Vec<Rewrite>, PatchError> {
    let doc = main.doc;
    let walk = walk(main, paragraph);
    let placed = place_cuts(&walk, doc, cuts)?;
    let first_edit = cuts.first().map_or(0, |cut| cut.edit);
    let w = prefix(doc, paragraph).map_err(super::at_edit(first_edit))?;
    let mut rewrites = Vec::new();
    for (index, piece) in walk.pieces.iter().enumerate() {
        let end = piece.start + piece.elem.text.len();
        let here: Vec<&Placed<'_>> = placed
            .iter()
            .filter(|cut| {
                cut.piece == index
                    || (!cut.range.is_empty()
                        && piece.start < cut.range.end
                        && cut.range.start < end)
            })
            .collect();
        let Some(first) = here.first() else {
            continue;
        };
        let mut text = String::new();
        let mut cursor = piece.start;
        for cut in &here {
            let from = cut.range.start.clamp(cursor, end);
            let raw_from = piece.elem.raw_offset(cursor - piece.start);
            let raw_to = piece.elem.raw_offset(from - piece.start);
            text.push_str(piece.elem.trimmed.get(raw_from..raw_to).unwrap_or_default());
            if cut.piece == index {
                text.push_str(cut.with);
            }
            cursor = cut.range.end.clamp(from, end);
        }
        let raw_rest = piece.elem.raw_offset(cursor - piece.start);
        text.push_str(piece.elem.trimmed.get(raw_rest..).unwrap_or_default());
        rewrites.push(Rewrite::node(
            first.edit,
            main.key(piece.node),
            text_element(&w, &text),
        ));
    }
    Ok(rewrites)
}

/// The text of a block whose text is `original` after the changes `cuts` of its paragraph,
/// each of whose ranges the text holds once, or none when one of them is not once in it. An add
/// after a range comes before an add before the next range at its end, an add before a range
/// before the range's new text, and adds at one place keep the order of the list.
pub(super) fn new_text(original: &str, cuts: &[TextCut<'_>]) -> Option<String> {
    let mut changes: Vec<(usize, u8, usize, Range<usize>, &str)> = Vec::new();
    for cut in cuts {
        let mut found = original.match_indices(cut.text);
        let (start, _) = found.next()?;
        if found.next().is_some() {
            return None;
        }
        let end = start.checked_add(cut.text.len())?;
        changes.push(match cut.change {
            TextShape::After(value) => (end, 0, cut.edit, end..end, value),
            TextShape::Before(value) => (start, 1, cut.edit, start..start, value),
            TextShape::Replace(value) => (start, 2, cut.edit, start..end, value),
            TextShape::Remove => (start, 2, cut.edit, start..end, ""),
        });
    }
    changes.sort_by_key(|(point, order, edit, _, _)| (*point, *order, *edit));
    let mut text = String::new();
    let mut cursor = 0;
    for (_, _, _, range, value) in changes {
        text.push_str(original.get(cursor..range.start)?);
        text.push_str(value);
        cursor = cursor.max(range.end);
    }
    text.push_str(original.get(cursor..)?);
    Some(text)
}
