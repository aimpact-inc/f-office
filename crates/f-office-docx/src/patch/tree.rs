//! The tree of a part that a patch changes: its bytes, its parsed document, the elements by the
//! start of their spans and the parent of each element; for the main document part also the
//! text blocks by their addresses, by which an address finds its element.

use std::collections::HashMap;
use std::ops::Range;

use f_office_xml::{Document, Error as XmlError, NodeId, NodeKey, XmlPart};

use super::PatchFault;
use crate::ns::W;
use crate::text_blocks::{Address, AddressStep, TextBlock, TextBlockKind};

/// The tree of one part.
pub(super) struct Tree<'t> {
    /// The part, whose version as read the tree reads.
    pub(super) part: &'t XmlPart,
    /// The part's bytes.
    pub(super) bytes: &'t [u8],
    /// The parsed part, with the namespaces of Strict read as those of Transitional.
    pub(super) doc: &'t Document,
    /// Each element by the start of its span.
    elements: HashMap<usize, NodeId>,
    /// Each text block by its address; none for a part other than the main document part.
    blocks: HashMap<&'t Address, &'t TextBlock>,
    /// The parent of each element.
    parents: HashMap<NodeId, NodeId>,
}

/// The element that an address of a block or a row names.
#[derive(Clone, Copy)]
pub(super) enum Target {
    /// A paragraph (`w:p`).
    Paragraph(NodeId),
    /// A table (`w:tbl`).
    Table(NodeId),
    /// A row (`w:tr`).
    Row {
        /// The row.
        node: NodeId,
    },
}

impl<'t> Tree<'t> {
    /// The tree of the part `part` as read, whose text blocks are `blocks`.
    pub(super) fn new(part: &'t XmlPart, blocks: &'t [TextBlock]) -> Self {
        let bytes = part.original_bytes();
        let doc = part.original();
        let mut elements = HashMap::new();
        let mut parents = HashMap::new();
        if let Ok(root) = doc.root() {
            let mut stack = vec![root];
            while let Some(node) = stack.pop() {
                if let Ok(span) = doc.span(node) {
                    elements.insert(span.start, node);
                }
                for child in doc.child_elements(node) {
                    parents.insert(child, node);
                    stack.push(child);
                }
            }
        }
        Self {
            part,
            bytes,
            doc,
            elements,
            blocks: blocks.iter().map(|block| (&block.address, block)).collect(),
            parents,
        }
    }

    /// The key in the part of the node `node` of the part as read.
    pub(super) fn key(&self, node: NodeId) -> NodeKey {
        self.part.key(node)
    }

    /// The parent of the element `node`.
    pub(super) fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.parents.get(&node).copied()
    }

    /// Whether `xml:space="preserve"` is in effect at `node`, inheriting from the nearest
    /// ancestor with an `xml:space` attribute.
    pub(super) fn preserve_space(&self, node: NodeId) -> bool {
        let mut current = Some(node);
        while let Some(id) = current {
            if let Some(space) = self.doc.attribute(id, Some(crate::ns::XML), "space") {
                return space == "preserve";
            }
            current = self.parent(id);
        }
        false
    }

    /// The part's bytes in `range`, as text.
    pub(super) fn text(&self, range: Range<usize>) -> String {
        String::from_utf8_lossy(self.bytes.get(range).unwrap_or_default()).into_owned()
    }

    /// The element whose span is `range` and whose name is `local`.
    fn element(
        &self,
        range: Option<&Range<usize>>,
        local: &str,
        at: &Address,
    ) -> Result<NodeId, PatchFault> {
        let range = range.ok_or_else(|| PatchFault::BlockWithoutElement(at.clone()))?;
        self.elements
            .get(&range.start)
            .copied()
            .filter(|&node| {
                self.doc.span(node).is_ok_and(|span| span == *range) && self.doc.is(node, W, local)
            })
            .ok_or_else(|| PatchFault::BlockWithoutElement(at.clone()))
    }

    /// The element of the block or the row at `at`.
    pub(super) fn target(&self, at: &Address) -> Result<Target, PatchFault> {
        if let Some(table) = at.table_of_row() {
            let block = self
                .blocks
                .get(&table)
                .ok_or_else(|| PatchFault::NoBlock(at.clone()))?;
            let (Some(AddressStep::Row(number)), TextBlockKind::Table { .. }) =
                (at.steps().last(), &block.kind)
            else {
                return Err(PatchFault::NoBlock(at.clone()));
            };
            let range = block
                .row_sources
                .get(number.get() - 1)
                .ok_or_else(|| PatchFault::NoBlock(at.clone()))?;
            let node = self.element(range.as_ref(), "tr", at)?;
            return Ok(Target::Row { node });
        }
        let block = self
            .blocks
            .get(at)
            .ok_or_else(|| PatchFault::NoBlock(at.clone()))?;
        Ok(match block.kind {
            TextBlockKind::Paragraph { .. } => {
                Target::Paragraph(self.element(block.source.as_ref(), "p", at)?)
            }
            TextBlockKind::Table { .. } => {
                Target::Table(self.element(block.source.as_ref(), "tbl", at)?)
            }
        })
    }

    /// The bytes of the span of `node`.
    pub(super) fn span(&self, node: NodeId) -> Range<usize> {
        self.doc.span(node).unwrap_or(0..0)
    }

    /// The span of `node`, or the fault of a part that has no spans.
    pub(super) fn checked_span(&self, node: NodeId) -> Result<Range<usize>, PatchFault> {
        self.doc.span(node).map_err(span_fault)
    }

    /// The span of the start tag of the element `node`, or the fault of a part that has no
    /// spans.
    pub(super) fn start_tag(&self, node: NodeId) -> Result<Range<usize>, PatchFault> {
        self.doc.start_tag_span(node).map_err(span_fault)
    }

    /// The section break (`w:sectPr`) of the section that holds the block `node`: the first
    /// one of the body at or after the block, in the properties of a paragraph outside a table
    /// or at the end of the body.
    pub(super) fn section_of(&self, node: NodeId) -> Option<NodeId> {
        let start = self.span(node).start;
        let in_cell = |mut current: NodeId| {
            while let Some(parent) = self.parent(current) {
                if self.doc.is(parent, W, "tc") {
                    return true;
                }
                current = parent;
            }
            false
        };
        self.elements
            .values()
            .copied()
            .filter(|&section| self.doc.is(section, W, "sectPr"))
            .filter(|&section| {
                self.parent(section).is_some_and(|parent| {
                    self.doc.is(parent, W, "body")
                        || (self.doc.is(parent, W, "pPr")
                            && self.parent(parent).is_some_and(|p| self.doc.is(p, W, "p")))
                })
            })
            .filter(|&section| !in_cell(section))
            .map(|section| (self.span(section).start, section))
            .filter(|(at, _)| *at >= start)
            .min_by_key(|(at, _)| *at)
            .map(|(_, section)| section)
    }
}

/// The fault of a span that the parsed part does not give.
fn span_fault(error: XmlError) -> PatchFault {
    match error {
        XmlError::NotUtf8(encoding) => PatchFault::PartNotUtf8(encoding),
        other => PatchFault::PartNotXml(other),
    }
}
