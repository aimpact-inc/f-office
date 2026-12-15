//! Where the body reader found a block, a row, a cell or a run in its part (its source span),
//! for the edits of `foffice` and of the editor: the walk that numbers the addresses of the
//! text blocks also gives their elements, so that a reader and an edit cannot name different
//! elements. Layout never reads it.

use std::ops::Range;

use f_office_xml::{Document, NodeId, NodeKey, XmlPart};

use crate::ns::W;

/// The element that a paragraph, a table, a row, a cell or a run was read from: the span of
/// the element in the bytes of its part, for a part read from its bytes, or the key of the
/// element in an editable part, for a part read from a version of it
/// ([`XmlPart::document_of`]). It is none for one that F-Office made itself, or one of a part
/// that has neither (a part not in UTF-8). A paragraph whose mark a tracked change deleted
/// can join the paragraphs after it; the paragraph that the reader reads then also names the
/// children of the paragraphs that it joined.
///
/// Every two values are equal, so that two blocks with the same content stay the same block
/// for the layout, wherever their elements lie: the layout compares and copies blocks, and
/// their places in the file must not change what it does.
#[derive(Clone, Debug, Default)]
pub struct SourceSpan {
    range: Option<Range<usize>>,
    key: Option<NodeKey>,
    /// For a paragraph that joined earlier paragraphs, the place of each child that the
    /// reader took from them, in order.
    joined: Vec<Place>,
}

/// Where the reader found a node: the start of its markup in the bytes of its part, or its key
/// in an editable part.
#[derive(Clone, Copy, Debug)]
struct Place {
    start: Option<usize>,
    key: Option<NodeKey>,
}

impl Place {
    fn of(doc: &Document, node: NodeId) -> Self {
        Self {
            start: doc.span(node).ok().map(|span| span.start),
            key: doc.key(node),
        }
    }

    /// The key of the node in `part`, which holds the part that the reader read: the key that
    /// it carries, or the key of the element of the part as read that starts at its start.
    fn key(self, part: &XmlPart) -> Option<NodeKey> {
        self.key.or_else(|| part.key_at(self.start?))
    }
}

impl SourceSpan {
    /// No span: a block that F-Office made itself.
    pub const NONE: Self = Self {
        range: None,
        key: None,
        joined: Vec::new(),
    };

    /// The element `node` of `doc`.
    pub(crate) fn of(doc: &Document, node: NodeId) -> Self {
        Self {
            range: doc.span(node).ok(),
            key: doc.key(node),
            joined: Vec::new(),
        }
    }

    /// The paragraph `node` of `doc`, with the children that it took from the paragraphs that
    /// it joined: the children that the document made before the paragraph itself, which only
    /// a join of paragraphs moves into it (a document makes each node after its parent).
    pub(crate) fn of_paragraph(doc: &Document, node: NodeId) -> Self {
        let mut span = Self::of(doc, node);
        span.joined = doc
            .children(node)
            .iter()
            .filter(|child| **child < node && !doc.is(**child, W, "pPr"))
            .map(|child| Place::of(doc, *child))
            .collect();
        span
    }

    /// The byte range of the element in its part.
    pub(crate) fn range(&self) -> Option<Range<usize>> {
        self.range.clone()
    }

    /// The key of the element in `part`, which holds the part that the reader read; `None` for
    /// one that F-Office made itself.
    pub(crate) fn key(&self, part: &XmlPart) -> Option<NodeKey> {
        Place {
            start: self.range.as_ref().map(|range| range.start),
            key: self.key,
        }
        .key(part)
    }

    /// For a paragraph, the paragraphs of `part` that its content comes from, in order: those
    /// that it joined, then its own element. Empty for one that F-Office made itself.
    pub(crate) fn segments(&self, part: &XmlPart) -> Vec<NodeKey> {
        let mut segments: Vec<NodeKey> = Vec::new();
        let joined = self.joined.iter().filter_map(|place| place.key(part));
        for paragraph in joined.filter_map(|child| enclosing_paragraph(part, child)) {
            if segments.last() != Some(&paragraph) {
                segments.push(paragraph);
            }
        }
        segments.extend(self.key(part));
        segments
    }

    /// Whether it names an element: a span in the bytes of its part or a key.
    pub(crate) const fn names_element(&self) -> bool {
        self.range.is_some() || self.key.is_some()
    }
}

/// The source spans of a paragraph and of each of its runs, in the order of its runs
/// (**Paragraph spans**), which the text map keeps for each paragraph that the reader read from
/// an element, so that the head of the paragraph's story text names the elements of its text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ParagraphSpans {
    /// The paragraph's.
    pub(crate) paragraph: SourceSpan,
    /// Each run's, in order.
    pub(crate) runs: Vec<SourceSpan>,
}

/// The nearest `w:p` of `part` that holds `node`, `node` itself among them.
fn enclosing_paragraph(part: &XmlPart, node: NodeKey) -> Option<NodeKey> {
    let mut at = Some(node);
    while let Some(key) = at {
        if part.is(key, W, "p") {
            return Some(key);
        }
        at = part.parent(key);
    }
    None
}

impl PartialEq for SourceSpan {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for SourceSpan {}

#[cfg(test)]
mod tests {
    use super::SourceSpan;

    #[test]
    fn two_spans_are_always_equal_and_keep_their_ranges() {
        let doc =
            f_office_xml::Document::parse(b"<a><b/><c/></a>", &f_office_xml::Limits::default())
                .unwrap();
        let root = doc.root().unwrap();
        let children: Vec<_> = doc.child_elements(root).collect();
        let (b, c) = (
            SourceSpan::of(&doc, children[0]),
            SourceSpan::of(&doc, children[1]),
        );
        assert_eq!(b, c);
        assert_eq!(b, SourceSpan::NONE);
        assert_eq!((b.range(), c.range()), (Some(3..7), Some(7..11)));
        assert_eq!(SourceSpan::NONE.range(), None);
    }

    #[test]
    fn finds_the_key_of_an_element_by_its_span_or_its_key() {
        let bytes: std::sync::Arc<[u8]> = std::sync::Arc::from(&b"<a><b/><c><d/></c></a>"[..]);
        let part =
            f_office_xml::XmlPart::parse(bytes, &f_office_xml::Limits::default(), &[]).unwrap();
        let doc = part.original();
        let root = doc.root().unwrap();
        let c = doc.child_elements(root).nth(1).unwrap();
        assert_eq!(SourceSpan::of(doc, c).key(&part), Some(part.key(c)));
        let made = part.document_of(part.key(c)).unwrap();
        let d = made.child_elements(made.root().unwrap()).next().unwrap();
        let d_key = part.children(part.key(c)).next();
        let span = SourceSpan::of(&made, d);
        assert_eq!(span.range(), None);
        assert_eq!(span.key(&part), d_key);
        assert_eq!(SourceSpan::NONE.key(&part), None);
    }
}
