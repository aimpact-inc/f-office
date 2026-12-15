//! What the edits of a transaction read of the XML around them: element names in the namespace
//! of WordprocessingML as written at a place, siblings, the marks and locks of paragraphs and
//! content controls, and the elements that a deleted range keeps.

use f_office_xml::{NodeKey, XmlPart};

use super::Refusal;
use crate::ns::W;

/// The qualified name of the WordprocessingML element `local` among the children of `at`.
pub(super) fn w_name(part: &XmlPart, at: NodeKey, local: &str) -> Result<String, Refusal> {
    part.qualified_name(at, W, local)
        .ok_or_else(|| Refusal::Xml(f_office_xml::Error::UnboundNamespace(W.to_owned())))
}

/// Every element of `part` once, from its root on.
pub(super) fn elements(part: &XmlPart) -> impl Iterator<Item = NodeKey> + '_ {
    let mut stack: Vec<NodeKey> = part.root_element().ok().into_iter().collect();
    std::iter::from_fn(move || {
        let node = stack.pop()?;
        stack.extend(
            part.children(node)
                .filter(|child| part.name(*child).is_some()),
        );
        Some(node)
    })
}

/// The index of `node` among the children of its parent.
pub(super) fn index_in_parent(part: &XmlPart, node: NodeKey) -> Option<usize> {
    let parent = part.parent(node)?;
    part.children(parent).position(|child| child == node)
}

/// The child element `w:{local}` of `node`.
pub(super) fn w_child(part: &XmlPart, node: NodeKey, local: &str) -> Option<NodeKey> {
    part.children(node).find(|child| part.is(*child, W, local))
}

/// Whether `node` is a paragraph of the current version's tree.
pub(super) fn is_paragraph(part: &XmlPart, node: NodeKey) -> bool {
    part.is(node, W, "p") && part.parent(node).is_some()
}

/// Whether the mark of the paragraph `paragraph` is deleted or moved away by a tracked change.
pub(super) fn mark_deleted(part: &XmlPart, paragraph: NodeKey) -> bool {
    w_child(part, paragraph, "pPr")
        .and_then(|properties| w_child(part, properties, "rPr"))
        .is_some_and(|mark| {
            w_child(part, mark, "del").is_some() || w_child(part, mark, "moveFrom").is_some()
        })
}

/// The elements that a story holds as blocks, or that hold blocks.
const BLOCKS: [&str; 5] = ["p", "tbl", "sdt", "customXml", "altChunk"];

/// Whether `node` is an element that is a block of its story or holds blocks.
pub(super) fn is_block(part: &XmlPart, node: NodeKey) -> bool {
    BLOCKS.iter().any(|local| part.is(node, W, local))
        || part
            .name(node)
            .is_some_and(|name| name.local == "AlternateContent")
}

/// The next element after `node` among its siblings that is a block or holds blocks.
pub(super) fn next_block(part: &XmlPart, node: NodeKey) -> Option<NodeKey> {
    let parent = part.parent(node)?;
    part.children(parent)
        .skip_while(|child| *child != node)
        .skip(1)
        .find(|child| is_block(part, *child))
}

/// The element before `node` among its siblings that is a block or holds blocks.
pub(super) fn previous_block(part: &XmlPart, node: NodeKey) -> Option<NodeKey> {
    let parent = part.parent(node)?;
    let before: Vec<NodeKey> = part
        .children(parent)
        .take_while(|child| *child != node)
        .collect();
    before
        .into_iter()
        .rev()
        .find(|child| is_block(part, *child))
}

/// The lock values of a content control (`w:lock`, ECMA-376 Part 1, 17.5.2.23) that forbid
/// a change of its content.
const CONTENT_LOCKS: [&str; 2] = ["contentLocked", "sdtContentLocked"];

/// The lock values of a content control that forbid its removal.
const CONTROL_LOCKS: [&str; 2] = ["sdtLocked", "sdtContentLocked"];

/// The lock of the content control `sdt`.
fn lock(part: &XmlPart, sdt: NodeKey) -> Option<&str> {
    let properties = w_child(part, sdt, "sdtPr")?;
    let lock = w_child(part, properties, "lock")?;
    part.attribute(lock, Some(W), "val")
}

/// Checks that no content control around `node` locks its content.
pub(super) fn check_unlocked(part: &XmlPart, node: NodeKey) -> Result<(), Refusal> {
    let mut at = part.parent(node);
    while let Some(element) = at {
        if part.is(element, W, "sdt")
            && lock(part, element).is_some_and(|lock| CONTENT_LOCKS.contains(&lock))
        {
            return Err(Refusal::Locked);
        }
        at = part.parent(element);
    }
    Ok(())
}

/// Checks that the element `node` may go: no content control within it, itself among them,
/// forbids its removal.
pub(super) fn check_removable(part: &XmlPart, node: NodeKey) -> Result<(), Refusal> {
    if part.is(node, W, "sdt") && lock(part, node).is_some_and(|lock| CONTROL_LOCKS.contains(&lock))
    {
        return Err(Refusal::Locked);
    }
    for child in part.children(node) {
        check_removable(part, child)?;
    }
    Ok(())
}

/// The elements that stand at a place of the text without taking any of it and that a deleted
/// range keeps at its place: the ends of bookmarks, comments, permissions and moves, and the
/// marks of proofing errors.
const MARKERS: [&str; 11] = [
    "bookmarkStart",
    "bookmarkEnd",
    "commentRangeStart",
    "commentRangeEnd",
    "permStart",
    "permEnd",
    "moveFromRangeStart",
    "moveFromRangeEnd",
    "moveToRangeStart",
    "moveToRangeEnd",
    "proofErr",
];

/// Whether `node` is an element that a deleted range keeps at its place.
pub(super) fn is_marker(part: &XmlPart, node: NodeKey) -> bool {
    MARKERS.iter().any(|local| part.is(node, W, local))
}

/// The markers within `node`, in order, outside the elements of other stories.
pub(super) fn markers_within(part: &XmlPart, node: NodeKey) -> Vec<NodeKey> {
    let mut found = Vec::new();
    let mut stack: Vec<NodeKey> = part.children(node).collect();
    stack.reverse();
    while let Some(at) = stack.pop() {
        if is_marker(part, at) {
            found.push(at);
        } else if !crate::text_source::is_other_story(part, at) {
            let mut children: Vec<NodeKey> = part.children(at).collect();
            children.reverse();
            stack.extend(children);
        }
    }
    found
}

/// The characters that end a paragraph, which no text of an edit holds.
pub(super) fn check_no_paragraph_break(text: &str) -> Result<(), Refusal> {
    if text.contains(['\r', '\u{2029}']) {
        return Err(Refusal::ParagraphBreak);
    }
    Ok(())
}

/// Whether text in a `w:t` element needs `xml:space="preserve"` to read as it is: XML
/// whitespace at its start or its end, which the reader trims otherwise.
pub(super) fn needs_preserve(text: &str) -> bool {
    let edge = |ch: char| matches!(ch, ' ' | '\t' | '\n' | '\r');
    text.starts_with(edge) || text.ends_with(edge)
}
