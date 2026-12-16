//! The changes that a lowering writes into an editable XML part, each new XML of one
//! operation at one place of the part (a **rewrite**), and the bytes of the part as read that
//! the place covers (its **footprint**): by them, a batch of operations finds two that change
//! one place. The rewrites of one part apply together: the places of each element's children
//! are found in the version that they were made for, and each element's changes go in from its
//! last child to its first, so that the places of the others stay where they were.

use std::collections::BTreeMap;
use std::ops::Range;

use f_office_xml::{AttributeSpan, Error as XmlError, NodeId, NodeKey, XmlPart};

/// Where a rewrite writes in its part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// In place of the node, with all that it holds.
    Node(NodeKey),
    /// In place of the nodes from the first to the last, which are children of one element in
    /// this order, with all that they hold.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the fields of a paragraph replace runs of siblings by it once they give rewrites"
        )
    )]
    Nodes(NodeKey, NodeKey),
    /// Before the node.
    Before(NodeKey),
    /// After the node.
    After(NodeKey),
    /// Before the first child of the element.
    First(NodeKey),
    /// After the last child of the element.
    Last(NodeKey),
    /// In place of every child of the element.
    Content(NodeKey),
    /// The value of the attribute of the element: in place of the value as written, or as a new
    /// attribute after the last one written.
    Attribute(NodeKey, AttributeName),
    /// No attribute of the element of the name: the attribute as written, with the white space
    /// before it, goes.
    NoAttribute(NodeKey, AttributeName),
}

/// The name of an attribute: its namespace URI (none for an unprefixed attribute), its local
/// name, and its name as an operation writes a new attribute of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AttributeName {
    /// The namespace URI.
    pub(crate) namespace: Option<String>,
    /// The local name.
    pub(crate) local: String,
    /// The qualified name that a new attribute takes.
    pub(crate) written: String,
}

/// Where an addition stands among the additions at one place of a part: after the node or the
/// start tag before the place, inside the element, or before the node or the end tag after the
/// place, and in the order of the operations on each side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Side {
    /// After the node before the place.
    After,
    /// Inside the element whose content holds the place.
    Inside,
    /// Before the node after the place.
    Before,
}

/// New XML of one operation at one place of an editable XML part (**rewrite**).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Rewrite {
    /// The index of the operation in its list, from 0.
    pub(crate) edit: usize,
    /// Where the new XML goes.
    pub(crate) place: Place,
    /// Where an addition stands among the additions at its place.
    pub(crate) side: Side,
    /// The new XML: none to remove what the place holds; for an attribute, its new value as
    /// text.
    pub(crate) xml: String,
}

impl Rewrite {
    /// The XML `xml` of the operation `edit` at `place`, inside its element.
    pub(crate) const fn new(edit: usize, place: Place, xml: String) -> Self {
        Self {
            edit,
            place,
            side: Side::Inside,
            xml,
        }
    }

    /// The XML `xml` of the operation `edit` in place of the node `node`.
    pub(crate) const fn node(edit: usize, node: NodeKey, xml: String) -> Self {
        Self::new(edit, Place::Node(node), xml)
    }

    /// The rewrite with its addition on the side `side` of its place.
    #[must_use]
    pub(crate) fn on(self, side: Side) -> Self {
        Self { side, ..self }
    }

    /// The bytes of the part as read that the rewrite covers (its **footprint**): the span of
    /// its node or nodes, the place before or after a node, the place after the start tag or
    /// before the end tag of an element, or its content; for an element written as one empty
    /// tag, an addition inside it covers the element's span. None for a node that the part as
    /// read does not hold.
    pub(crate) fn footprint(&self, part: &XmlPart) -> Option<Range<usize>> {
        let span = |node| part.source_span(node);
        match &self.place {
            Place::Node(node) => span(*node),
            Place::Nodes(first, last) => Some(span(*first)?.start..span(*last)?.end),
            Place::Before(node) => span(*node).map(|span| span.start..span.start),
            Place::After(node) => span(*node).map(|span| span.end..span.end),
            Place::Attribute(element, name) => attribute_footprint(part, *element, name),
            Place::NoAttribute(element, name) => {
                let id = part.original_node(*element)?;
                written_attribute(part, id, name).map(|written| written.whole)
            }
            Place::First(element) | Place::Last(element) | Place::Content(element) => {
                inside_footprint(part, *element, &self.place)
            }
        }
    }
}

/// The footprint of the value of the attribute `name` of the element `element`: its value as
/// written, or the place of a new attribute after the last one written.
fn attribute_footprint(
    part: &XmlPart,
    element: NodeKey,
    name: &AttributeName,
) -> Option<Range<usize>> {
    let id = part.original_node(element)?;
    if let Some(written) = written_attribute(part, id, name) {
        return Some(written.value);
    }
    let span = part.source_span(element)?;
    let tag = part.original().start_tag_span(id).ok()?;
    // An empty-element tag ends in `/>`, a start tag in `>`.
    let close = if tag.end == span.end { 2 } else { 1 };
    let point = tag.end.saturating_sub(close);
    Some(point..point)
}

/// The footprint of an addition at `place` inside the element `element`, or of its content:
/// the place after its start tag or before its end tag, or the content between them; the
/// element's span when it is written as one empty tag.
fn inside_footprint(part: &XmlPart, element: NodeKey, place: &Place) -> Option<Range<usize>> {
    let span = part.source_span(element)?;
    let id = part.original_node(element)?;
    let open = part.original().start_tag_span(id).ok()?.end;
    if open == span.end {
        return Some(span);
    }
    let close = super::tags::end_tag_start(part.original_bytes(), &span);
    Some(match place {
        Place::First(_) => open..open,
        Place::Last(_) => close..close,
        _ => open..close,
    })
}

/// Where the attribute `name` of the element `id` of the part as read stands in its bytes; a
/// namespace declaration is no such attribute.
pub(crate) fn written_attribute(
    part: &XmlPart,
    id: NodeId,
    name: &AttributeName,
) -> Option<AttributeSpan> {
    let doc = part.original();
    let element = doc.element(id)?;
    let index = element.attributes.into_iter().position(|attribute| {
        let declaration = matches!(
            (attribute.name.prefix, attribute.name.local),
            (Some("xmlns"), _) | (None, "xmlns")
        );
        !declaration
            && attribute.name.local == name.local
            && attribute.name.namespace.map(|ns| doc.namespace_uri(ns)) == name.namespace.as_deref()
    })?;
    doc.attribute_span(id, index).ok()
}

/// Why the rewrites of a part could not be written: the operation of the first rewrite that
/// failed, and the fault of the part.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the patch planner writes rewrites as splices until every producer gives them"
    )
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RewriteFault {
    /// The index of the operation in its list, from 0.
    pub(crate) edit: usize,
    /// What the part refused.
    pub(crate) fault: XmlError,
}

/// One rewrite at the children of an element: the range of its children that it replaces, in
/// the version that the rewrites were made for.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the patch planner writes rewrites as splices until every producer gives them"
    )
)]
struct Normal {
    parent: NodeKey,
    children: Range<usize>,
    side: Side,
    edit: usize,
    xml: String,
}

/// Writes `rewrites`, made for the current version of `part`, into it. The rewrites must not
/// overlap where one of them replaces nodes; additions at one place go in by their side and
/// then by their operation.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the patch planner writes rewrites as splices until every producer gives them"
    )
)]
pub(crate) fn apply(part: &mut XmlPart, rewrites: Vec<Rewrite>) -> Result<(), RewriteFault> {
    let mut by_parent: BTreeMap<NodeKey, Vec<Normal>> = BTreeMap::new();
    for rewrite in rewrites {
        let fault = |fault| RewriteFault {
            edit: rewrite.edit,
            fault,
        };
        match &rewrite.place {
            Place::Attribute(element, name) => part
                .set_attribute(
                    *element,
                    name.namespace.as_deref(),
                    &name.local,
                    &rewrite.xml,
                )
                .map_err(fault)?,
            Place::NoAttribute(element, name) => part
                .remove_attribute(*element, name.namespace.as_deref(), &name.local)
                .map_err(fault)?,
            _ => {
                let normal = normal(part, rewrite)?;
                by_parent.entry(normal.parent).or_default().push(normal);
            }
        }
    }
    for (parent, mut changes) in by_parent {
        changes.sort_by_key(|change| {
            (
                change.children.start,
                !change.children.is_empty(),
                change.side,
                change.edit,
            )
        });
        write_children(part, parent, changes)?;
    }
    Ok(())
}

/// Writes the changes `changes` of the children of `parent`, in the order of their places,
/// from the last to the first; additions at one place go in as one.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the patch planner writes rewrites as splices until every producer gives them"
    )
)]
fn write_children(
    part: &mut XmlPart,
    parent: NodeKey,
    changes: Vec<Normal>,
) -> Result<(), RewriteFault> {
    let mut groups: Vec<Normal> = Vec::new();
    for change in changes {
        match groups.last_mut() {
            Some(last)
                if last.children.is_empty()
                    && change.children.is_empty()
                    && last.children.start == change.children.start =>
            {
                last.xml.push_str(&change.xml);
            }
            _ => groups.push(change),
        }
    }
    for change in groups.into_iter().rev() {
        part.replace_children(parent, change.children, &change.xml)
            .map_err(|fault| RewriteFault {
                edit: change.edit,
                fault,
            })?;
    }
    Ok(())
}

/// The rewrite `rewrite` as a change of the children of one element.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the patch planner writes rewrites as splices until every producer gives them"
    )
)]
fn normal(part: &XmlPart, rewrite: Rewrite) -> Result<Normal, RewriteFault> {
    let fault = |fault| RewriteFault {
        edit: rewrite.edit,
        fault,
    };
    let at = |node: NodeKey| -> Result<(NodeKey, usize), RewriteFault> {
        let parent = part
            .parent(node)
            .ok_or_else(|| fault(XmlError::NoSuchNode))?;
        let index = part
            .children(parent)
            .position(|child| child == node)
            .ok_or_else(|| fault(XmlError::NoSuchNode))?;
        Ok((parent, index))
    };
    let (parent, children) = match rewrite.place {
        Place::Node(node) => {
            let (parent, index) = at(node)?;
            (parent, index..index + 1)
        }
        Place::Nodes(first, last) => {
            let (parent, start) = at(first)?;
            let (other, end) = at(last)?;
            if other != parent || end < start {
                return Err(fault(XmlError::OutOfRange));
            }
            (parent, start..end + 1)
        }
        Place::Before(node) => {
            let (parent, index) = at(node)?;
            (parent, index..index)
        }
        Place::After(node) => {
            let (parent, index) = at(node)?;
            (parent, index + 1..index + 1)
        }
        Place::First(element) => (element, 0..0),
        Place::Last(element) => {
            let count = part.child_count(element);
            (element, count..count)
        }
        Place::Content(element) => (element, 0..part.child_count(element)),
        Place::Attribute(..) | Place::NoAttribute(..) => {
            return Err(fault(XmlError::NoSuchNode));
        }
    };
    Ok(Normal {
        parent,
        children,
        side: rewrite.side,
        edit: rewrite.edit,
        xml: rewrite.xml,
    })
}

#[cfg(test)]
mod tests;
