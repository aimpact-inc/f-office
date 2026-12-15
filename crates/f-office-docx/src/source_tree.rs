//! What the walks of a paragraph's source read of an XML tree, the same for a parsed part
//! ([`Document`]) and a version of an editable part ([`XmlPart`]), so that one walk serves the
//! edits of `foffice` on the part as read and the edits of the editor on its current version.

use f_office_xml::{Document, NodeId, NodeKey, XmlPart};

/// An XML tree that a walk of a paragraph's source reads: its elements by name, their element
/// children and attributes, the namespaces of the prefixes in scope, and the text below a node.
pub(crate) trait SourceTree {
    /// A node of the tree.
    type Node: Copy + Eq + std::fmt::Debug;

    /// Whether `node` is an element with this namespace URI and local name.
    fn is(&self, node: Self::Node, namespace: &str, local: &str) -> bool;

    /// The local name of the element `node`; `None` for another node.
    fn local_name(&self, node: Self::Node) -> Option<&str>;

    /// The element children of `node`, in order.
    fn element_children(&self, node: Self::Node) -> impl Iterator<Item = Self::Node> + '_;

    /// The value of the attribute `namespace` and `local` of the element `node`.
    fn attribute(&self, node: Self::Node, namespace: Option<&str>, local: &str) -> Option<&str>;

    /// The namespace that the prefix `prefix` binds at the element `node`, after the aliases
    /// of the tree's part.
    fn prefix_namespace(&self, node: Self::Node, prefix: &str) -> Option<&str>;

    /// The text of the text nodes below `node`, in order.
    fn text_content(&self, node: Self::Node) -> String;
}

impl SourceTree for Document {
    type Node = NodeId;

    fn is(&self, node: NodeId, namespace: &str, local: &str) -> bool {
        Self::is(self, node, namespace, local)
    }

    fn local_name(&self, node: NodeId) -> Option<&str> {
        self.element(node).map(|element| element.name.local)
    }

    fn element_children(&self, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.child_elements(node)
    }

    fn attribute(&self, node: NodeId, namespace: Option<&str>, local: &str) -> Option<&str> {
        Self::attribute(self, node, namespace, local)
    }

    fn prefix_namespace(&self, node: NodeId, prefix: &str) -> Option<&str> {
        Self::prefix_namespace(self, node, prefix)
    }

    fn text_content(&self, node: NodeId) -> String {
        Self::text_content(self, node)
    }
}

impl SourceTree for XmlPart {
    type Node = NodeKey;

    fn is(&self, node: NodeKey, namespace: &str, local: &str) -> bool {
        Self::is(self, node, namespace, local)
    }

    fn local_name(&self, node: NodeKey) -> Option<&str> {
        self.name(node).map(|name| name.local)
    }

    fn element_children(&self, node: NodeKey) -> impl Iterator<Item = NodeKey> + '_ {
        self.children(node)
            .filter(move |child| self.name(*child).is_some())
    }

    fn attribute(&self, node: NodeKey, namespace: Option<&str>, local: &str) -> Option<&str> {
        Self::attribute(self, node, namespace, local)
    }

    fn prefix_namespace(&self, node: NodeKey, prefix: &str) -> Option<&str> {
        Self::prefix_namespace(self, node, prefix)
    }

    fn text_content(&self, node: NodeKey) -> String {
        let mut out = String::new();
        for text in text_nodes(self, node) {
            out.push_str(&self.text(text).unwrap_or_default());
        }
        out
    }
}

/// The text nodes below `node` in the current version of `part`, in order; `node` itself when it
/// is one.
pub(crate) fn text_nodes(part: &XmlPart, node: NodeKey) -> Vec<NodeKey> {
    let mut found = Vec::new();
    let mut stack = vec![node];
    while let Some(at) = stack.pop() {
        if part.text(at).is_some() {
            found.push(at);
            continue;
        }
        let children: Vec<NodeKey> = part.children(at).collect();
        stack.extend(children.into_iter().rev());
    }
    found
}
