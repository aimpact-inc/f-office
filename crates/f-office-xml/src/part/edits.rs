//! The edits of a part: new XML in place of children, a moved node, new text in place of a range
//! of a text node's text, and a set or removed attribute. Each edit checks all that it needs
//! first and changes nothing when it fails, and each holds the part's limits.

use std::ops::Range;
use std::sync::Arc;

use super::names::source_has;
use super::text::{self, Piece};
use super::{AttributeChange, Edit, Entry, NodeKey, Place, Source, XmlPart};
use crate::{Document, Error, NodeId};

/// The namespace of the attributes that declare namespaces (Namespaces in XML 1.0, 3).
const XMLNS_NAMESPACE: &str = "http://www.w3.org/2000/xmlns/";

impl XmlPart {
    /// Puts the nodes of `xml` in place of the children `range` of the element `parent`, and
    /// gives their keys: an insertion for an empty range, a removal for empty XML. The XML is
    /// parsed as content of `parent` with the namespace declarations in scope there
    /// ([`XmlPart::namespaces_in_scope`]) and the part's aliases, and it is written as given.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoSuchNode`] for a `parent` that is no element of the current version,
    /// [`Error::OutOfRange`] for a range past its children, the errors of
    /// [`Document::parse_fragment`], and [`Error::TooDeep`] or [`Error::TooManyNodes`] when the
    /// part would break its limits.
    pub fn replace_children(
        &mut self,
        parent: NodeKey,
        range: Range<usize>,
        xml: &str,
    ) -> Result<Vec<NodeKey>, Error> {
        self.attached_element(parent)?;
        if range.start > range.end || range.end > self.child_count(parent) {
            return Err(Error::OutOfRange);
        }
        let in_scope = self.namespaces_in_scope(parent);
        let aliases: Vec<(&str, &str)> = (self.shared.aliases.iter())
            .map(|(from, to)| (from.as_str(), to.as_str()))
            .collect();
        let (document, tops) = Document::parse_fragment_with_aliases(
            xml.as_bytes(),
            &in_scope,
            &aliases,
            &self.shared.limits,
        )?
        .into_parts();
        let removed: Vec<NodeKey> = range
            .clone()
            .filter_map(|index| self.child(parent, index))
            .collect();
        let removed_nodes: usize = removed.iter().map(|key| self.subtree_size(*key)).sum();
        let added = document.nodes.len().saturating_sub(1);
        self.check_nodes(removed_nodes, added)?;
        let depth = self.open_ancestors(parent);
        if tops
            .iter()
            .any(|top| depth + open_height(&document, *top) > self.shared.limits.max_depth)
        {
            return Err(Error::TooDeep);
        }
        let keys = self.add_source(xml, document, &tops, parent);
        let mut children = self.edited_children(parent);
        for _ in range.clone() {
            children.remove(range.start);
        }
        children.insert(range.start, &keys);
        for key in removed {
            self.set_place(key, Place::Detached);
        }
        self.change_element(parent, |edit| edit.children = Some(children));
        self.root.nodes = self.root.nodes - removed_nodes + added;
        Ok(keys)
    }

    /// Moves the node `node` to the children of the element `parent`, to stand at `index` among
    /// them once it has left its place. The node keeps its key and its bytes; when a prefix that
    /// it uses binds another namespace at `parent`, or none, the node carries a declaration of
    /// the prefix that it had.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoSuchNode`] for a node outside an element of the current version or a
    /// `parent` that is no element of it, [`Error::MoveIntoItself`] for a `parent` within the
    /// node, [`Error::OutOfRange`] for an index past the children, and [`Error::TooDeep`] when
    /// the part would break its limits.
    pub fn move_node(&mut self, node: NodeKey, parent: NodeKey, index: usize) -> Result<(), Error> {
        let old_parent = self
            .parent(node)
            .filter(|_| self.attached(node))
            .ok_or(Error::NoSuchNode)?;
        self.attached_element(parent)?;
        if self.within(parent, node) {
            return Err(Error::MoveIntoItself);
        }
        let room = self.child_count(parent) - usize::from(old_parent == parent);
        if index > room {
            return Err(Error::OutOfRange);
        }
        if self.open_ancestors(parent) + self.open_height(node) > self.shared.limits.max_depth {
            return Err(Error::TooDeep);
        }
        let carried = self.carried(node, old_parent, parent);
        let mut old = self.edited_children(old_parent);
        if let Some(at) = old.position(node) {
            old.remove(at);
        }
        self.change_element(old_parent, |edit| edit.children = Some(old));
        let mut new = self.edited_children(parent);
        new.insert(index, &[node]);
        self.change_element(parent, |edit| edit.children = Some(new));
        self.set_place(node, Place::Child(parent));
        if !carried.is_empty() {
            self.change_element(node, |edit| edit.declarations.extend(carried));
        }
        Ok(())
    }

    /// Puts `text` in place of the bytes `range` of the decoded text of the text node `node`:
    /// an insertion for an empty range, a deletion for empty text. The rest of the text keeps
    /// its bytes as written.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoSuchNode`] for a node that is no text node of the current version,
    /// [`Error::OutOfRange`] for a range past its text or off the boundaries of its characters,
    /// and [`Error::NotXmlCharacter`] for text that XML cannot hold.
    pub fn replace_text(
        &mut self,
        node: NodeKey,
        range: Range<usize>,
        text: &str,
    ) -> Result<(), Error> {
        text::check_characters(text)?;
        let view = self
            .view(node)
            .filter(|_| self.attached(node))
            .ok_or(Error::NoSuchNode)?;
        let source = view
            .source
            .document
            .text(view.id)
            .ok_or(Error::NoSuchNode)?;
        let whole = [Piece::Source(0..source.len())];
        let pieces = match view.edit {
            Edit::Text(pieces) => pieces.as_slice(),
            Edit::None | Edit::Element(_) => &whole,
        };
        let current = text::text_of(pieces, source);
        let pieces = text::replaced(pieces, &current, &range, text)?;
        let mut entry = view.entry();
        entry.edit = Edit::Text(Arc::new(pieces));
        entry.changed = true;
        self.store(node, entry);
        Ok(())
    }

    /// Sets the attribute `namespace` and `local` of the element `element` to `value`, in place
    /// of the value as written or as a new attribute. Pass `None` as the namespace for an
    /// unprefixed attribute; a new attribute of a namespace takes a prefix that binds it there.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoSuchNode`] for a node that is no element of the current version,
    /// [`Error::NamespaceDeclaration`] for a namespace declaration, [`Error::Syntax`] for a
    /// local name that is no name, [`Error::NotXmlCharacter`] for a value that XML cannot hold,
    /// and [`Error::UnboundNamespace`] for a new attribute of a namespace that no prefix binds
    /// at the element.
    pub fn set_attribute(
        &mut self,
        element: NodeKey,
        namespace: Option<&str>,
        local: &str,
        value: &str,
    ) -> Result<(), Error> {
        check_attribute_name(namespace, local)?;
        text::check_characters(value)?;
        let view = self.attached_element(element)?;
        let changed = view.element_edit().is_some_and(|edit| {
            edit.attributes
                .iter()
                .any(|change| change.is(namespace, local))
        });
        let prefix = match namespace {
            Some(uri) if !changed && !source_has(&view, namespace, local) => Some(
                self.prefix_for(element, uri)
                    .ok_or_else(|| Error::UnboundNamespace(uri.to_owned()))?,
            ),
            _ => None,
        };
        let value = value.to_owned();
        self.change_element(element, |edit| {
            match edit
                .attributes
                .iter_mut()
                .find(|change| change.is(namespace, local))
            {
                Some(change) => change.value = Some(value),
                None => edit.attributes.push(AttributeChange {
                    namespace: namespace.map(str::to_owned),
                    local: local.to_owned(),
                    prefix,
                    value: Some(value),
                }),
            }
        });
        Ok(())
    }

    /// Removes the attribute `namespace` and `local` of the element `element`, when it has one.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoSuchNode`] for a node that is no element of the current version, and
    /// [`Error::NamespaceDeclaration`] for a namespace declaration.
    pub fn remove_attribute(
        &mut self,
        element: NodeKey,
        namespace: Option<&str>,
        local: &str,
    ) -> Result<(), Error> {
        check_attribute_name(namespace, local)?;
        self.attached_element(element)?;
        if self.attribute(element, namespace, local).is_none() {
            return Ok(());
        }
        self.change_element(element, |edit| {
            match edit
                .attributes
                .iter_mut()
                .find(|change| change.is(namespace, local))
            {
                Some(change) => change.value = None,
                None => edit.attributes.push(AttributeChange {
                    namespace: namespace.map(str::to_owned),
                    local: local.to_owned(),
                    prefix: None,
                    value: None,
                }),
            }
        });
        Ok(())
    }

    /// The carried declarations that `node` needs at `new_parent`: each prefix that it uses
    /// without declaring it and that binds another URI at `new_parent` than at `old_parent`,
    /// with the URI there; an empty default namespace for the default namespace that
    /// `old_parent` left unbound. A prefix other than the default cannot be undeclared, so a
    /// prefix that `old_parent` left unbound stays as it is.
    pub(super) fn carried(
        &self,
        node: NodeKey,
        old_parent: NodeKey,
        new_parent: NodeKey,
    ) -> Vec<(String, String)> {
        self.free_prefixes(node)
            .into_iter()
            .filter_map(|prefix| {
                let before = self.binding(old_parent, &prefix);
                if before == self.binding(new_parent, &prefix) {
                    return None;
                }
                match before {
                    Some(uri) => Some((prefix, uri.to_owned())),
                    None => prefix.is_empty().then(|| (prefix, String::new())),
                }
            })
            .collect()
    }

    /// Adds the nodes of a parsed fragment, whose nodes at its top `tops` go below `parent`,
    /// and gives the keys of those.
    fn add_source(
        &mut self,
        xml: &str,
        document: Document,
        tops: &[NodeId],
        parent: NodeKey,
    ) -> Vec<NodeKey> {
        let base = self.shared.take_keys(document.nodes.len());
        let source = Arc::new(Source::new(
            Arc::from(xml.as_bytes()),
            Arc::new(document),
            base,
        ));
        let mut stack: Vec<(NodeId, Place)> = tops
            .iter()
            .rev()
            .map(|id| (*id, Place::Child(parent)))
            .collect();
        while let Some((id, place)) = stack.pop() {
            let key = source.key(id);
            stack.extend(
                source
                    .document
                    .children(id)
                    .iter()
                    .rev()
                    .map(|child| (*child, Place::Child(key))),
            );
            let entry = Entry {
                source: Arc::clone(&source),
                id,
                place,
                edit: Edit::None,
                changed: false,
            };
            self.root.entries.insert(key.0, entry);
        }
        tops.iter().map(|id| source.key(*id)).collect()
    }

    /// Checks that the tree keeps to the part's limit of nodes with `removed` nodes less and
    /// `added` more.
    fn check_nodes(&self, removed: usize, added: usize) -> Result<(), Error> {
        let after = (self.root.nodes - removed)
            .checked_add(added)
            .ok_or(Error::TooManyNodes)?;
        if after > self.shared.limits.max_nodes {
            return Err(Error::TooManyNodes);
        }
        Ok(())
    }

    /// The nodes of the subtree of `key`, itself among them.
    fn subtree_size(&self, key: NodeKey) -> usize {
        1 + self
            .children(key)
            .map(|child| self.subtree_size(child))
            .sum::<usize>()
    }

    /// The elements from the root element down to the element `key`, itself among them: each
    /// is written with a start tag and an end tag once it holds a child.
    fn open_ancestors(&self, key: NodeKey) -> usize {
        let mut count = 0;
        let mut at = Some(key);
        while let Some(element) = at {
            count += 1;
            at = self.parent(element);
        }
        count
    }

    /// The most elements written with a start tag and an end tag, one within the other, from the
    /// node `key` down, as the reader counts its depth.
    fn open_height(&self, key: NodeKey) -> usize {
        let Some(view) = self.view(key).filter(super::NodeView::is_element) else {
            return 0;
        };
        let below = self
            .children(key)
            .map(|child| self.open_height(child))
            .max();
        let open = below.is_some() || !view.source.empty_tag(view.id);
        usize::from(open) + below.unwrap_or(0)
    }

    /// Whether `key` is `ancestor` or stands within it.
    fn within(&self, key: NodeKey, ancestor: NodeKey) -> bool {
        let mut at = Some(key);
        while let Some(node) = at {
            if node == ancestor {
                return true;
            }
            at = self.parent(node);
        }
        false
    }
}

/// [`XmlPart::open_height`] of the node `id` of a parsed fragment.
fn open_height(document: &Document, id: NodeId) -> usize {
    if document.element(id).is_none() {
        return 0;
    }
    let below = document
        .children(id)
        .iter()
        .map(|child| open_height(document, *child))
        .max();
    let open = below.is_some()
        || document
            .nodes
            .get(id.0 as usize)
            .is_some_and(|node| node.span.end != node.start_tag_end);
    usize::from(open) + below.unwrap_or(0)
}

impl AttributeChange {
    pub(super) fn is(&self, namespace: Option<&str>, local: &str) -> bool {
        self.namespace.as_deref() == namespace && self.local == local
    }
}

/// Checks that an attribute edit names an attribute that is no namespace declaration, with a
/// local name that XML allows.
fn check_attribute_name(namespace: Option<&str>, local: &str) -> Result<(), Error> {
    if namespace == Some(XMLNS_NAMESPACE) || (namespace.is_none() && local == "xmlns") {
        return Err(Error::NamespaceDeclaration);
    }
    let mut chars = local.chars();
    let first = chars
        .next()
        .is_some_and(|ch| ch == '_' || ch.is_alphabetic());
    if first && chars.all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.')) {
        return Ok(());
    }
    Err(Error::Syntax(format!("{local:?} is not a local name")))
}
