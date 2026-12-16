//! The arenas of a [`Document`] as its builders fill them (**Document arena**): the reader of a
//! part's bytes, and the assembly of a node of an editable part's version
//! ([`crate::XmlPart::document_of`]). Both give names, namespaces and scopes one entry each,
//! note a prefix that no declaration binds once, and count the nodes against one limit, so that
//! a document of either has the same form and the same limits.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::part::NodeKey;
use crate::{
    ArenaAttr, Document, Error, Limits, NamespaceId, Node, NodeId, Scope, ScopeId, SliceRange,
    StrSpan, push_str_arena,
};

/// The arenas of a document that a builder fills.
pub(crate) struct Arena {
    pub(crate) nodes: Vec<Node>,
    pub(crate) children_pool: Vec<NodeId>,
    pub(crate) attrs: Vec<ArenaAttr>,
    pub(crate) strings: String,
    /// The names of elements and attributes and their prefixes, each stored once in `strings`.
    names: HashMap<String, StrSpan>,
    namespaces: Vec<String>,
    namespace_ids: HashMap<String, NamespaceId>,
    scopes: Vec<Scope>,
    undeclared_prefixes: Vec<String>,
    undeclared_seen: HashSet<String>,
    /// The most nodes that the document may hold.
    max_nodes: usize,
}

impl Arena {
    /// Empty arenas of a document of at most `limits.max_nodes` nodes.
    pub(crate) fn new(limits: &Limits) -> Self {
        Self {
            nodes: Vec::new(),
            children_pool: Vec::new(),
            attrs: Vec::new(),
            strings: String::new(),
            names: HashMap::new(),
            namespaces: Vec::new(),
            namespace_ids: HashMap::new(),
            scopes: Vec::new(),
            undeclared_prefixes: Vec::new(),
            undeclared_seen: HashSet::new(),
            max_nodes: limits.max_nodes,
        }
    }

    /// The name `name` of an element, an attribute or a prefix, stored once.
    pub(crate) fn name(&mut self, name: &str) -> StrSpan {
        if name.is_empty() {
            return StrSpan::EMPTY;
        }
        if let Some(&span) = self.names.get(name) {
            return span;
        }
        let span = push_str_arena(&mut self.strings, name);
        self.names.insert(name.to_owned(), span);
        span
    }

    /// The namespace `uri`, after the aliases that the builder resolved, stored once.
    pub(crate) fn namespace(&mut self, uri: &str) -> NamespaceId {
        if let Some(id) = self.namespace_ids.get(uri) {
            return *id;
        }
        let id = NamespaceId(u32::try_from(self.namespaces.len()).unwrap_or(u32::MAX));
        self.namespaces.push(uri.to_owned());
        self.namespace_ids.insert(uri.to_owned(), id);
        id
    }

    /// Notes the prefix `prefix`, which no declaration binds, once.
    pub(crate) fn undeclared(&mut self, prefix: &str) {
        if self.undeclared_seen.insert(prefix.to_owned()) {
            self.undeclared_prefixes.push(prefix.to_owned());
        }
    }

    /// A new scope inside `outer` with the declarations `bindings`, each a prefix (`""` for the
    /// default namespace) with the namespace that it binds; `outer` when they are none.
    ///
    /// # Errors
    ///
    /// Returns [`Error::TooManyNodes`] when the document has as many scopes as an ID counts.
    pub(crate) fn scope(
        &mut self,
        outer: Option<ScopeId>,
        bindings: Vec<(String, NamespaceId)>,
    ) -> Result<Option<ScopeId>, Error> {
        if bindings.is_empty() {
            return Ok(outer);
        }
        let id = ScopeId(u32::try_from(self.scopes.len()).map_err(|_| Error::TooManyNodes)?);
        self.scopes.push(Scope { outer, bindings });
        Ok(Some(id))
    }

    /// Adds the node `node` and gives its ID.
    ///
    /// # Errors
    ///
    /// Returns [`Error::TooManyNodes`] when the document already holds as many nodes as its
    /// limit allows.
    pub(crate) fn node(&mut self, node: Node) -> Result<NodeId, Error> {
        if self.nodes.len() >= self.max_nodes {
            return Err(Error::TooManyNodes);
        }
        let id = NodeId(u32::try_from(self.nodes.len()).map_err(|_| Error::TooManyNodes)?);
        self.nodes.push(node);
        Ok(id)
    }

    /// Gives the node `parent` the nodes `children`, in their order.
    pub(crate) fn set_children(&mut self, parent: NodeId, children: &[NodeId]) {
        let range = if children.is_empty() {
            SliceRange::EMPTY
        } else {
            let start = u32::try_from(self.children_pool.len()).unwrap_or(u32::MAX);
            let len = u32::try_from(children.len()).unwrap_or(u32::MAX);
            self.children_pool.extend_from_slice(children);
            SliceRange { start, len }
        };
        if let Some(node) = self.nodes.get_mut(parent.0 as usize) {
            node.children = range;
        }
    }

    /// The document of the arenas, whose nodes at the top are `top`, that names `encoding`,
    /// and whose nodes have the keys `keys` in an editable part, when it was made from one.
    pub(crate) fn finish(
        self,
        top: Vec<NodeId>,
        encoding: Option<String>,
        keys: Option<Arc<[NodeKey]>>,
    ) -> Document {
        Document {
            nodes: self.nodes,
            children_pool: self.children_pool,
            attrs: self.attrs,
            strings: self.strings,
            top,
            namespaces: self.namespaces,
            scopes: self.scopes,
            undeclared_prefixes: self.undeclared_prefixes,
            encoding,
            keys,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Arena;
    use crate::{ArenaKind, Error, Limits, Node, NodeId, SliceRange, Span, StrSpan};

    fn text() -> Node {
        Node {
            kind: ArenaKind::Text(StrSpan::EMPTY),
            children: SliceRange::EMPTY,
            scope: None,
            span: Span::default(),
            start_tag_end: 0,
        }
    }

    #[test]
    fn counts_the_nodes_against_the_limit_of_the_document() {
        let mut arena = Arena::new(&Limits {
            max_nodes: 2,
            ..Limits::default()
        });
        assert_eq!(arena.node(text()).map(|id| id.0), Ok(0));
        assert_eq!(arena.node(text()).map(|id| id.0), Ok(1));
        assert_eq!(arena.node(text()), Err(Error::TooManyNodes));
        arena.set_children(NodeId(0), &[NodeId(1)]);
        let document = arena.finish(vec![NodeId(0)], None, None);
        assert_eq!(document.children(NodeId(0)), [NodeId(1)]);
        assert_eq!(document.children(NodeId(1)), []);
    }

    #[test]
    fn stores_each_name_namespace_and_undeclared_prefix_once() {
        let mut arena = Arena::new(&Limits::default());
        let name = arena.name("rPr");
        assert_eq!(arena.name("rPr"), name);
        assert_eq!(arena.name(""), StrSpan::EMPTY);
        let namespace = arena.namespace("urn:one");
        assert_eq!(arena.namespace("urn:one"), namespace);
        assert_ne!(arena.namespace("urn:two"), namespace);
        assert!(arena.scope(None, Vec::new()).unwrap().is_none());
        let outer = arena
            .scope(None, vec![("a".to_owned(), namespace)])
            .unwrap();
        assert!(arena.scope(outer, Vec::new()).unwrap().is_some());
        arena.undeclared("x");
        arena.undeclared("x");
        arena.undeclared("y");
        let document = arena.finish(Vec::new(), None, None);
        assert_eq!(document.undeclared_prefixes(), ["x", "y"]);
    }
}
