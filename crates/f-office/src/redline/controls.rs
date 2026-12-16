//! The content controls of a redline's paragraphs.
//!
//! Word's comparison of two documents holds the content controls of the revised document
//! (`w:sdt` around runs of a paragraph) and none that only the original holds, and no change
//! mark stands for a content control that one document lacks. A change inside a content control
//! stands inside it, and a change across its edge splits at the edge, each part on its side.
//!
//! The redline reads the content controls of each pair of paragraphs that it compares, with the
//! range of the paragraph's text that each holds. A content control of the original pairs with
//! one of the revised document when their texts overlap, once the original's text is mapped
//! onto the revised document's by the comparison of the two texts. The original's content
//! controls that pair with none go before the comparison, their content kept, and the text
//! inside each pair of content controls, and the text between them, compares apart, so that no
//! change crosses an edge.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::ops::Range;

use f_office_xml::{Document as XmlDoc, Error as XmlError, NodeId, NodeKey, XmlPart};

use super::W_NS;
use super::markup::{place, replace_node};

/// The elements of a paragraph that hold none of its text.
const NO_TEXT: [&str; 4] = ["pPr", "rPr", "sdtPr", "sdtEndPr"];

/// A content control of a paragraph: its `w:sdt`, and the range of the paragraph's text, in
/// bytes, that its content holds.
struct Control {
    node: NodeId,
    text: Range<usize>,
}

/// An edge of a content control: the control's index, whether it is the control's end, and its
/// place in the paragraph's text, in bytes.
#[derive(Clone, Copy)]
struct Edge {
    control: usize,
    end: bool,
    at: usize,
}

/// The content controls of a paragraph, with the paragraph's text.
pub(super) struct Controls {
    /// The text of the paragraph's `w:t` elements.
    text: String,
    /// The content controls that the paragraph holds, in document order.
    held: Vec<Control>,
    /// The edges of the content controls, in document order.
    edges: Vec<Edge>,
}

impl Controls {
    /// The content controls of the paragraph `paragraph` of `doc`, whose text is `text`;
    /// `None` when the text of its `w:t` elements is other than `text`.
    pub(super) fn of(doc: &XmlDoc, paragraph: NodeId, text: &str) -> Option<Self> {
        let mut controls = Self {
            text: String::with_capacity(text.len()),
            held: Vec::new(),
            edges: Vec::new(),
        };
        controls.read(doc, paragraph);
        (controls.text == text).then_some(controls)
    }

    /// Whether the paragraph holds no content control.
    pub(super) fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    fn read(&mut self, doc: &XmlDoc, node: NodeId) {
        for child in doc.child_elements(node) {
            if doc.is(child, W_NS, "t") {
                self.text.push_str(&doc.text_content(child));
            } else if doc.is(child, W_NS, "sdt") {
                self.control(doc, child);
            } else if !NO_TEXT.iter().any(|local| doc.is(child, W_NS, local)) {
                self.read(doc, child);
            }
        }
    }

    fn control(&mut self, doc: &XmlDoc, node: NodeId) {
        let control = self.held.len();
        let start = self.text.len();
        self.held.push(Control {
            node,
            text: start..start,
        });
        self.edges.push(Edge {
            control,
            end: false,
            at: start,
        });
        if let Some(content) = doc.child(node, W_NS, "sdtContent") {
            self.read(doc, content);
        }
        let end = self.text.len();
        if let Some(read) = self.held.get_mut(control) {
            read.text.end = end;
        }
        self.edges.push(Edge {
            control,
            end: true,
            at: end,
        });
    }

    /// The `w:sdt` elements of the content controls that `pairs`, as [`pairs`] gives them with
    /// `self` as the original, leaves out.
    pub(super) fn unpaired(&self, pairs: &[(usize, usize)]) -> Vec<NodeId> {
        (self.held.iter().enumerate())
            .filter(|(index, _)| !pairs.iter().any(|&(old, _)| old == *index))
            .map(|(_, control)| control.node)
            .collect()
    }

    /// The edges of the content controls `paired`, in document order, each with the number of
    /// its control among `paired`.
    fn paired_edges(&self, paired: impl Iterator<Item = usize>) -> Vec<Edge> {
        let number: HashMap<usize, usize> = paired
            .enumerate()
            .map(|(number, index)| (index, number))
            .collect();
        (self.edges.iter())
            .filter_map(|edge| {
                Some(Edge {
                    control: *number.get(&edge.control)?,
                    ..*edge
                })
            })
            .collect()
    }
}

/// The content controls of `old`, an original paragraph, paired with those of `new`, the
/// revised paragraph, as (index in `old`, index in `new`), in order. A content control of `old`
/// pairs with the first one of `new`, after the last one paired, whose text overlaps its own
/// text mapped onto the revised paragraph's text by `map`, which takes a place of the
/// original's text and whether it ends a range.
pub(super) fn pairs(
    old: &Controls,
    new: &Controls,
    map: impl Fn(usize, bool) -> usize,
) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    let mut next = 0;
    for (index, control) in old.held.iter().enumerate() {
        let mapped = map(control.text.start, false)..map(control.text.end, true);
        let found = (new.held.iter().enumerate().skip(next))
            .find(|(_, other)| overlap(&mapped, &other.text));
        if let Some((other, _)) = found {
            pairs.push((index, other));
            next = other + 1;
        }
    }
    pairs
}

/// Whether two ranges of one text overlap: share a character, or touch where one is empty.
fn overlap(a: &Range<usize>, b: &Range<usize>) -> bool {
    if a.is_empty() || b.is_empty() {
        a.start <= b.end && b.start <= a.end
    } else {
        a.start < b.end && b.start < a.end
    }
}

/// The ranges of the original's and the revised paragraph's text from one edge of the paired
/// content controls `pairs` to the next, in order: the text before the first edge, inside or
/// between content controls, and after the last edge. `None` when the paired content controls
/// do not nest alike in the two paragraphs.
pub(super) fn segments(
    old: &Controls,
    new: &Controls,
    pairs: &[(usize, usize)],
) -> Option<Vec<(Range<usize>, Range<usize>)>> {
    let old_edges = old.paired_edges(pairs.iter().map(|&(index, _)| index));
    let new_edges = new.paired_edges(pairs.iter().map(|&(_, index)| index));
    let alike = (old_edges.iter().map(|edge| (edge.control, edge.end)))
        .eq(new_edges.iter().map(|edge| (edge.control, edge.end)));
    if !alike {
        return None;
    }
    let mut segments = Vec::with_capacity(old_edges.len() + 1);
    let (mut from_old, mut from_new) = (0, 0);
    for (old_edge, new_edge) in old_edges.iter().zip(&new_edges) {
        segments.push((from_old..old_edge.at, from_new..new_edge.at));
        (from_old, from_new) = (old_edge.at, new_edge.at);
    }
    segments.push((from_old..old.text.len(), from_new..new.text.len()));
    Some(segments)
}

/// Takes each content control of `part` whose markup the part as read holds at a span of
/// `dropped` out of the part, and leaves the elements of its content in its place, each with a
/// declaration of a prefix that it uses and that binds another namespace there, or none
/// ([`XmlPart::move_node`]). A content control inside another one of `dropped` stays in the
/// content, for the next comparison to take out.
///
/// # Errors
///
/// Returns [`XmlError`] when the part as read holds no element at a span of `dropped`, or when
/// an edit cannot be made ([`XmlPart::move_node`], [`XmlPart::replace_children`]).
pub(super) fn unwrap(part: &mut XmlPart, mut dropped: Vec<Range<usize>>) -> Result<(), XmlError> {
    dropped.sort_by_key(|span| (span.start, Reverse(span.end)));
    let mut at = 0;
    for span in dropped {
        if span.start < at {
            continue;
        }
        at = span.end;
        let control = part.key_at(span.start).ok_or(XmlError::NoSuchNode)?;
        let content = (part.children(control)).find(|&child| part.is(child, W_NS, "sdtContent"));
        let elements: Vec<NodeKey> = content.map_or_else(Vec::new, |content| {
            (part.children(content))
                .filter(|&child| part.name(child).is_some())
                .collect()
        });
        let (parent, index) = place(part, control)?;
        for (offset, element) in elements.into_iter().enumerate() {
            part.move_node(element, parent, index + offset)?;
        }
        replace_node(part, control, "")?;
    }
    Ok(())
}
