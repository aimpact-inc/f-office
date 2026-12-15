//! A node of a version of a part as a document of its own ([`XmlPart::document_of`]), for a
//! reader that reads a parsed [`Document`]: the version's names, attributes and text, without
//! writing the node's bytes and parsing them again. Each node of the document knows its key in
//! the part ([`Document::key`]), so that what a reader reads from it names the part's nodes.

use std::collections::HashMap;
use std::sync::Arc;

use super::names::{declared_prefix, find_change, source_attributes, source_has};
use super::{NodeKey, NodeView, XmlPart};
use crate::{
    ArenaAttr, ArenaKind, Document, Error, NamespaceId, Node, NodeId, Scope, ScopeId, SliceRange,
    Span, StrSpan, push_str_arena,
};

/// The namespace that the reader gives to the attributes that declare namespaces (Namespaces in
/// XML 1.0, 3).
const XMLNS_NAMESPACE: &str = "http://www.w3.org/2000/xmlns/";

impl XmlPart {
    /// The node `key` of the current version, with all that it holds, as a document of its own
    /// whose only node at the top it is. The document holds each node as the version gives it:
    /// an element's name, its attributes (its namespace declarations among them, as written,
    /// then its carried declarations) and its children, and the text of each text node; empty
    /// text is left out, as a reader of the written bytes would find none. The scope of the
    /// namespace declarations at the node is the one in scope at it in the version, so that a
    /// prefix in an attribute's value reads as it reads in the part. The document has no spans
    /// ([`Error::NoSpans`]), and [`Document::key`] gives the key of each of its nodes.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoSuchNode`] for a key of no node of the current version's tree.
    pub fn document_of(&self, key: NodeKey) -> Result<Document, Error> {
        if !self.attached(key) {
            return Err(Error::NoSuchNode);
        }
        let mut assembly = Assembly::new(self);
        let outer = self
            .parent(key)
            .and_then(|parent| assembly.scope_at(parent));
        let top = assembly.node(key, outer)?.ok_or(Error::NoSuchNode)?;
        Ok(assembly.finish(top))
    }

    /// The element `parent` of the current version holding only the nodes `children`, each
    /// with all that it holds, in their order, as a document of its own whose only node at the
    /// top `parent` is: a reader reads chosen children of an element as it reads them in the
    /// element, without the others. The nodes need not be children of `parent`, so that nodes
    /// from other places of the part that a reader looks up can stand beside them. Each node
    /// takes the scope of the namespace declarations in scope at its own place in the version,
    /// and each node of the document knows its key ([`Document::key`]), as in
    /// [`Self::document_of`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoSuchNode`] when `parent` or one of `children` is no node of the
    /// current version's tree, or `parent` is no element.
    pub fn document_of_children(
        &self,
        parent: NodeKey,
        children: &[NodeKey],
    ) -> Result<Document, Error> {
        if !self.attached(parent) || children.iter().any(|child| !self.attached(*child)) {
            return Err(Error::NoSuchNode);
        }
        let mut assembly = Assembly::new(self);
        let outer = self
            .parent(parent)
            .and_then(|above| assembly.scope_at(above));
        let view = self.view(parent).ok_or(Error::NoSuchNode)?;
        let (top, scope) = assembly.open_element(parent, &view, outer)?;
        let mut nodes = Vec::with_capacity(children.len());
        for &child in children {
            let at = match self.parent(child) {
                Some(above) if above == parent => scope,
                Some(above) => assembly.scope_at(above),
                None => None,
            };
            nodes.extend(assembly.node(child, at)?);
        }
        assembly.close_element(top, nodes);
        Ok(assembly.finish(top))
    }

    /// The element of the part as read whose markup starts at the byte `offset` of its bytes
    /// ([`Document::span`]); `None` when no element starts there.
    #[must_use]
    pub fn key_at(&self, offset: usize) -> Option<NodeKey> {
        let original = self.original();
        let steps = original.steps_to(offset)?;
        let id = match steps.last() {
            Some(id) => *id,
            None => original.root().ok()?,
        };
        Some(self.key(id))
    }
}

/// The arenas of the document that [`XmlPart::document_of`] makes.
struct Assembly<'p> {
    part: &'p XmlPart,
    nodes: Vec<Node>,
    keys: Vec<NodeKey>,
    children_pool: Vec<NodeId>,
    attrs: Vec<ArenaAttr>,
    strings: String,
    names: HashMap<String, StrSpan>,
    namespaces: Vec<String>,
    namespace_ids: HashMap<String, NamespaceId>,
    scopes: Vec<Scope>,
    undeclared_prefixes: Vec<String>,
}

impl<'p> Assembly<'p> {
    fn new(part: &'p XmlPart) -> Self {
        Self {
            part,
            nodes: Vec::new(),
            keys: Vec::new(),
            children_pool: Vec::new(),
            attrs: Vec::new(),
            strings: String::new(),
            names: HashMap::new(),
            namespaces: Vec::new(),
            namespace_ids: HashMap::new(),
            scopes: Vec::new(),
            undeclared_prefixes: Vec::new(),
        }
    }

    fn finish(self, top: NodeId) -> Document {
        Document {
            nodes: self.nodes,
            children_pool: self.children_pool,
            attrs: self.attrs,
            strings: self.strings,
            top: vec![top],
            namespaces: self.namespaces,
            scopes: self.scopes,
            undeclared_prefixes: self.undeclared_prefixes,
            encoding: None,
            keys: Some(Arc::from(self.keys)),
        }
    }

    /// The scope of every namespace declaration in scope at the element `key` of the version.
    fn scope_at(&mut self, key: NodeKey) -> Option<ScopeId> {
        let bindings: Vec<(String, String)> = self.part.namespaces_in_scope(key);
        self.add_scope(None, bindings)
    }

    /// A new scope inside `outer` with the declarations `bindings`, each a prefix with its URI
    /// as written; `outer` when they are none.
    fn add_scope(
        &mut self,
        outer: Option<ScopeId>,
        bindings: Vec<(String, String)>,
    ) -> Option<ScopeId> {
        if bindings.is_empty() {
            return outer;
        }
        let bindings = bindings
            .into_iter()
            .map(|(prefix, uri)| {
                let uri = self.part.shared.alias(&uri).to_owned();
                (prefix, self.namespace(&uri))
            })
            .collect();
        let id = ScopeId(u32::try_from(self.scopes.len()).unwrap_or(u32::MAX));
        self.scopes.push(Scope { outer, bindings });
        Some(id)
    }

    /// Adds the node `key` and all that it holds, in the scope `scope`; `None` for empty text.
    fn node(&mut self, key: NodeKey, scope: Option<ScopeId>) -> Result<Option<NodeId>, Error> {
        let part = self.part;
        let view = part.view(key).ok_or(Error::NoSuchNode)?;
        let document = &view.source.document;
        let kind = match document.nodes.get(view.id.0 as usize).map(|node| node.kind) {
            Some(ArenaKind::Element { .. }) => return self.element(key, &view, scope).map(Some),
            Some(ArenaKind::Text(_)) => {
                let text = part.text(key).unwrap_or_default();
                if text.is_empty() {
                    return Ok(None);
                }
                ArenaKind::Text(push_str_arena(&mut self.strings, &text))
            }
            Some(ArenaKind::Other(span)) => ArenaKind::Other(push_str_arena(
                &mut self.strings,
                span.slice(&document.strings),
            )),
            None => return Err(Error::NoSuchNode),
        };
        Ok(Some(self.push(kind, key, None)))
    }

    /// Adds the element `key`, whose node of the version is `view`, and its children.
    fn element(
        &mut self,
        key: NodeKey,
        view: &NodeView<'_>,
        outer: Option<ScopeId>,
    ) -> Result<NodeId, Error> {
        let (id, scope) = self.open_element(key, view, outer)?;
        let mut children = Vec::new();
        for child in self.part.children(key) {
            children.extend(self.node(child, scope)?);
        }
        self.close_element(id, children);
        Ok(id)
    }

    /// Adds the element `key`, whose node of the version is `view`, without its children, in
    /// the scope `outer`; gives the element and the scope of its children.
    fn open_element(
        &mut self,
        key: NodeKey,
        view: &NodeView<'_>,
        outer: Option<ScopeId>,
    ) -> Result<(NodeId, Option<ScopeId>), Error> {
        let part = self.part;
        let name = part.name(key).ok_or(Error::NoSuchNode)?;
        let start = self.attrs.len();
        self.attributes(view);
        let attrs = SliceRange {
            start: u32::try_from(start).unwrap_or(u32::MAX),
            len: u32::try_from(self.attrs.len() - start).unwrap_or(u32::MAX),
        };
        let declared = part
            .declarations(key)
            .into_iter()
            .map(|(prefix, uri)| (prefix.to_owned(), uri.to_owned()))
            .collect();
        let scope = self.add_scope(outer, declared);
        let kind = ArenaKind::Element {
            prefix: name.prefix.map(|prefix| self.name(prefix)),
            local: self.name(name.local),
            namespace: self.name_namespace(name.prefix, name.namespace),
            attrs,
        };
        Ok((self.push(kind, key, scope), scope))
    }

    /// Gives the element `id` the nodes `children`.
    fn close_element(&mut self, id: NodeId, children: Vec<NodeId>) {
        let range = SliceRange {
            start: u32::try_from(self.children_pool.len()).unwrap_or(u32::MAX),
            len: u32::try_from(children.len()).unwrap_or(u32::MAX),
        };
        self.children_pool.extend(children);
        if let Some(node) = self.nodes.get_mut(id.0 as usize) {
            node.children = range;
        }
    }

    /// Adds the attributes of the element of the version `view`, in their order as written,
    /// its namespace declarations among them: those of its source with their changes, then the
    /// added ones, then its carried declarations.
    fn attributes(&mut self, view: &NodeView<'_>) {
        let document = &view.source.document;
        let changes = view.element_edit().map_or(&[][..], |edit| &edit.attributes);
        for attribute in source_attributes(view) {
            let attribute = attribute.view(&document.strings);
            let namespace = attribute
                .name
                .namespace
                .map(|id| document.namespace_uri(id));
            let value = match declared_prefix(&attribute.name) {
                Some(_) => Some(attribute.value),
                None => find_change(changes, namespace, attribute.name.local)
                    .map_or(Some(attribute.value), |change| change.value.as_deref()),
            };
            if let Some(value) = value {
                self.attribute(
                    (attribute.name.prefix, attribute.name.local),
                    namespace,
                    value,
                );
            }
        }
        for change in changes {
            if let Some(value) = &change.value
                && !source_has(view, change.namespace.as_deref(), &change.local)
            {
                let name = (change.prefix.as_deref(), change.local.as_str());
                self.attribute(name, change.namespace.as_deref(), value);
            }
        }
        if let Some(edit) = view.element_edit() {
            for (prefix, uri) in &edit.declarations {
                self.declaration(prefix, uri);
            }
        }
    }

    /// Adds the attribute `(prefix, local)` of the namespace `namespace` with `value`.
    fn attribute(
        &mut self,
        (prefix, local): (Option<&str>, &str),
        namespace: Option<&str>,
        value: &str,
    ) {
        let entry = ArenaAttr {
            prefix: prefix.map(|prefix| self.name(prefix)),
            local: self.name(local),
            namespace: self.name_namespace(prefix, namespace),
            value: push_str_arena(&mut self.strings, value),
            place: None,
        };
        self.attrs.push(entry);
    }

    /// Adds the declaration of `prefix` (`""` for the default namespace) as `uri`, named as the
    /// reader names it: a declaration of a prefix in the namespace of declarations, that of the
    /// default namespace in none.
    fn declaration(&mut self, prefix: &str, uri: &str) {
        let (prefix, local, namespace) = if prefix.is_empty() {
            (None, self.name("xmlns"), None)
        } else {
            let namespace = self.namespace(XMLNS_NAMESPACE);
            (Some(self.name("xmlns")), self.name(prefix), Some(namespace))
        };
        let entry = ArenaAttr {
            prefix,
            local,
            namespace,
            value: push_str_arena(&mut self.strings, uri),
            place: None,
        };
        self.attrs.push(entry);
    }

    fn push(&mut self, kind: ArenaKind, key: NodeKey, scope: Option<ScopeId>) -> NodeId {
        let id = NodeId(u32::try_from(self.nodes.len()).unwrap_or(u32::MAX));
        self.nodes.push(Node {
            kind,
            children: SliceRange::EMPTY,
            scope,
            span: Span::default(),
            start_tag_end: 0,
        });
        self.keys.push(key);
        id
    }

    fn name(&mut self, name: &str) -> StrSpan {
        if let Some(span) = self.names.get(name) {
            return *span;
        }
        let span = push_str_arena(&mut self.strings, name);
        self.names.insert(name.to_owned(), span);
        span
    }

    /// The namespace of a name with `prefix` whose namespace is `uri`, noting a prefix that no
    /// declaration binds as the parser notes it.
    fn name_namespace(&mut self, prefix: Option<&str>, uri: Option<&str>) -> Option<NamespaceId> {
        if let (Some(prefix), None) = (prefix, uri)
            && !self.undeclared_prefixes.iter().any(|known| known == prefix)
        {
            self.undeclared_prefixes.push(prefix.to_owned());
        }
        uri.map(|uri| self.namespace(uri))
    }

    /// The namespace `uri`, which the aliases of the part already resolved.
    fn namespace(&mut self, uri: &str) -> NamespaceId {
        if let Some(id) = self.namespace_ids.get(uri) {
            return *id;
        }
        let id = NamespaceId(u32::try_from(self.namespaces.len()).unwrap_or(u32::MAX));
        self.namespaces.push(uri.to_owned());
        self.namespace_ids.insert(uri.to_owned(), id);
        id
    }
}
