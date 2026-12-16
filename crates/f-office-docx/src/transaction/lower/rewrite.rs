//! The changes that a lowering writes into an editable XML part, each new XML of one
//! operation at one place of the part, with the bytes of the part as read that the place
//! covers: by them, a batch of operations finds two that change one place.

use std::ops::Range;

use f_office_xml::{NodeKey, XmlPart};

/// Where a rewrite writes in its part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// In place of the node, with all that it holds.
    Node(NodeKey),
}

/// New XML of one operation at one place of an editable XML part (**rewrite**).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Rewrite {
    /// The index of the operation in its list, from 0.
    pub(crate) edit: usize,
    /// Where the new XML goes.
    pub(crate) place: Place,
    /// The new XML: none to remove what the place holds.
    pub(crate) xml: String,
}

impl Rewrite {
    /// The XML `xml` of the operation `edit` in place of the node `node`.
    pub(crate) const fn node(edit: usize, node: NodeKey, xml: String) -> Self {
        Self {
            edit,
            place: Place::Node(node),
            xml,
        }
    }

    /// The bytes of the part as read that the rewrite covers (its footprint): the span of its
    /// node; none for a node that the part as read does not hold.
    pub(crate) fn footprint(&self, part: &XmlPart) -> Option<Range<usize>> {
        match self.place {
            Place::Node(node) => part.source_span(node),
        }
    }
}
