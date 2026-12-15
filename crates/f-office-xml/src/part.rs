//! An XML part that edits change, with every version of its edits.
//!
//! The part keeps its bytes and its parsed tree as read, which never change, and the current
//! version of its edits ([`XmlRoot`]): the nodes that an edit changed, added, moved or removed,
//! in a map that the versions share. A copy of a version costs a few references, and an edit
//! copies only the nodes on the path to what it changes, so that a version kept for undo costs
//! almost nothing. Each node has a key ([`NodeKey`]) that stays the same in every version.
//!
//! The written part ([`XmlPart::to_bytes`]) takes each node that no edit touched, with all
//! that it holds, as its bytes were read, so that the part without edits is the same bytes and
//! an edit changes only the bytes of what it changes. New XML is parsed with the namespace
//! declarations in scope at its place, and a node moved to a place where a prefix that it uses
//! binds another namespace carries a declaration of that prefix with it (a **carried
//! declaration**). The limits of the part hold for every version.

mod children;
mod copy;
mod edits;
mod names;
mod subtree;
mod table;
mod text;
mod write;

#[cfg(test)]
mod properties;
#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};

use children::Children;
use table::Table;
use text::Piece;

use crate::{ArenaKind, Document, Error, Limits, NodeId};

/// A node of an [`XmlPart`], the same in every version of the part. A node of the part as read
/// has the key of its [`NodeId`] ([`XmlPart::key`]), and a new node a key that no other node of
/// the part had in any version. A key is internal to the running program: the written part
/// holds no trace of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeKey(u64);

/// A name of an element or an attribute of an [`XmlPart`], with the URI of its namespace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ResolvedName<'a> {
    /// The prefix as written, if any.
    pub prefix: Option<&'a str>,
    /// The local name.
    pub local: &'a str,
    /// The namespace URI of the name, after the aliases of the part's parse; `None` for a name
    /// in no namespace.
    pub namespace: Option<&'a str>,
}

/// An attribute of an element of an [`XmlPart`], other than a namespace declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ResolvedAttribute<'a> {
    /// The attribute's name.
    pub name: ResolvedName<'a>,
    /// The value, with its references resolved.
    pub value: &'a str,
}

/// The children of an element in one version of an [`XmlPart`] (**child list**), which a list
/// of the same element's children in another version tells its changes from
/// ([`ChildList::changes_since`]). A list costs a few references: the versions of a part share
/// the parts of their lists that no edit changed.
#[derive(Clone, Debug)]
pub struct ChildList(Children);

impl ChildList {
    /// The number of children.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the list holds no child.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.len() == 0
    }

    /// The child at `index`.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<NodeKey> {
        self.0.get(index)
    }

    /// Where this list differs from `older`, a list of the same element's children in another
    /// version: the children that both share from their start and from their end are the same.
    /// The parts that the two versions share pass whole, so the cost follows the depth of the
    /// lists and the children that changed, not the number of children.
    #[must_use]
    pub fn changes_since(&self, older: &Self) -> ChildChanges {
        self.0.changes_since(&older.0)
    }
}

/// Where a list of an element's children differs from an older one (**child changes**): the
/// children of the older list from `start`, `removed` of them, gave way to `inserted` children of
/// the newer list from `start`, and the children before and after them are the same in both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChildChanges {
    /// The place of the first child that differs.
    pub start: usize,
    /// The children of the older list from `start` that the newer list does not have there.
    pub removed: usize,
    /// The children of the newer list from `start` that take their place.
    pub inserted: usize,
}

/// Bytes with the tree that was parsed from them: the part as read, or the new XML of an edit.
pub(crate) struct Source {
    bytes: Arc<[u8]>,
    document: Arc<Document>,
    /// The key of the node whose [`NodeId`] is 0; the keys of the others follow.
    base: u64,
}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Source")
            .field("bytes", &self.bytes.len())
            .field("nodes", &self.document.nodes.len())
            .field("base", &self.base)
            .finish()
    }
}

impl Source {
    pub(crate) const fn new(bytes: Arc<[u8]>, document: Arc<Document>, base: u64) -> Self {
        Self {
            bytes,
            document,
            base,
        }
    }

    fn key(&self, id: NodeId) -> NodeKey {
        NodeKey(self.base + u64::from(id.0))
    }

    fn span(&self, id: NodeId) -> Range<usize> {
        self.document.nodes.get(id.0 as usize).map_or(0..0, |node| {
            node.span.start as usize..node.span.end as usize
        })
    }

    fn start_tag_end(&self, id: NodeId) -> usize {
        self.document
            .nodes
            .get(id.0 as usize)
            .map_or(0, |node| node.start_tag_end as usize)
    }

    fn bytes(&self, range: Range<usize>) -> &[u8] {
        self.bytes.get(range).unwrap_or_default()
    }

    /// Whether the element `id` was written as an empty-element tag (`<a/>`).
    fn empty_tag(&self, id: NodeId) -> bool {
        self.span(id).end == self.start_tag_end(id)
    }
}

/// What every version of a part shares.
#[derive(Debug)]
struct Shared {
    original: Arc<Source>,
    /// The parent of each node of the part as read, by its [`NodeId`]; `u32::MAX` for a node
    /// at the top.
    parents: OnceLock<Vec<u32>>,
    aliases: Vec<(String, String)>,
    limits: Limits,
    /// The key of the next new node.
    next_key: AtomicU64,
}

/// One version of the edits of an [`XmlPart`]: what [`XmlPart::root`] gives to keep, and
/// [`XmlPart::restore`] takes back, as an undo does. A copy costs a few references, and the
/// versions share every node that neither changed.
#[derive(Clone, Debug)]
pub struct XmlRoot {
    part: Weak<Shared>,
    entries: Table<Entry>,
    /// The nodes of the version's tree.
    nodes: usize,
}

/// An XML part that edits change: its bytes and tree as read, and the current version of its
/// edits. A copy costs a few references, and an edit of one copy leaves the others as they are.
#[derive(Clone, Debug)]
pub struct XmlPart {
    shared: Arc<Shared>,
    root: XmlRoot,
}

/// Where a node stands in a version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// At the top of the part.
    Top,
    /// A child of this element.
    Child(NodeKey),
    /// Removed from the tree.
    Detached,
}

/// A node that an edit changed, added, moved or removed, or whose descendant it changed.
#[derive(Clone, Debug)]
struct Entry {
    source: Arc<Source>,
    id: NodeId,
    place: Place,
    edit: Edit,
    /// Whether the node or a node below it differs from its source.
    changed: bool,
}

/// What edits changed in a node itself.
#[derive(Clone, Debug)]
enum Edit {
    None,
    Element(Arc<ElementEdit>),
    Text(Arc<Vec<Piece>>),
}

/// What edits changed in an element.
#[derive(Clone, Debug, Default)]
struct ElementEdit {
    /// The changed, added and removed attributes, in the order of the edits.
    attributes: Vec<AttributeChange>,
    /// The carried declarations: each prefix (`""` for the default namespace) with its URI as
    /// written.
    declarations: Vec<(String, String)>,
    /// The children; `None` while they are the source's.
    children: Option<Children>,
}

/// An attribute that an edit set or removed.
#[derive(Clone, Debug)]
struct AttributeChange {
    namespace: Option<String>,
    local: String,
    /// The prefix that an added attribute is written with.
    prefix: Option<String>,
    /// The new value; `None` for a removed attribute.
    value: Option<String>,
}

/// A node of a version, borrowed.
#[derive(Clone, Copy)]
struct NodeView<'a> {
    source: &'a Arc<Source>,
    id: NodeId,
    place: Place,
    edit: &'a Edit,
    changed: bool,
}

impl<'a> NodeView<'a> {
    fn element_edit(&self) -> Option<&'a ElementEdit> {
        match self.edit {
            Edit::Element(edit) => Some(edit),
            Edit::None | Edit::Text(_) => None,
        }
    }

    fn is_element(&self) -> bool {
        matches!(
            self.source.document.nodes.get(self.id.0 as usize),
            Some(node) if matches!(node.kind, ArenaKind::Element { .. })
        )
    }

    fn entry(&self) -> Entry {
        Entry {
            source: Arc::clone(self.source),
            id: self.id,
            place: self.place,
            edit: self.edit.clone(),
            changed: self.changed,
        }
    }
}

/// The children of a node of an [`XmlPart`] in order ([`XmlPart::children`]).
#[derive(Clone, Debug)]
pub struct ChildKeys<'a> {
    inner: ChildKeysInner<'a>,
}

#[derive(Clone, Debug)]
enum ChildKeysInner<'a> {
    Source(&'a Source, std::slice::Iter<'a, NodeId>),
    Edited(children::Iter<'a>),
}

impl Iterator for ChildKeys<'_> {
    type Item = NodeKey;

    fn next(&mut self) -> Option<NodeKey> {
        match &mut self.inner {
            ChildKeysInner::Source(source, ids) => ids.next().map(|id| source.key(*id)),
            ChildKeysInner::Edited(keys) => keys.next(),
        }
    }
}

/// The edit that a node has when no edit changed it.
static NO_EDIT: Edit = Edit::None;

impl XmlPart {
    /// Reads a part for editing, each namespace URI on the left of an alias pair read as the
    /// URI on the right, as [`Document::parse_with_aliases`] reads it; new XML of an edit reads
    /// with the same aliases.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Document::parse_with_aliases`], and [`Error::NotUtf8`] for a part
    /// that is not in UTF-8.
    pub fn parse(
        bytes: Arc<[u8]>,
        limits: &Limits,
        aliases: &[(&str, &str)],
    ) -> Result<Self, Error> {
        let document = Document::parse_with_aliases(&bytes, limits, aliases)?;
        if let Some(encoding) = &document.encoding {
            return Err(Error::NotUtf8(encoding.clone()));
        }
        let count = u64::try_from(document.nodes.len()).map_err(|_| Error::TooManyNodes)?;
        let nodes = document.nodes.len();
        let shared = Arc::new(Shared {
            original: Arc::new(Source::new(bytes, Arc::new(document), 0)),
            parents: OnceLock::new(),
            aliases: aliases
                .iter()
                .map(|(from, to)| ((*from).to_owned(), (*to).to_owned()))
                .collect(),
            limits: *limits,
            next_key: AtomicU64::new(count),
        });
        Ok(Self {
            root: XmlRoot {
                part: Arc::downgrade(&shared),
                entries: Table::new(),
                nodes,
            },
            shared,
        })
    }

    /// The tree of the part as read, which edits leave as it is.
    #[must_use]
    pub fn original(&self) -> &Document {
        &self.shared.original.document
    }

    /// The bytes of the part as read.
    #[must_use]
    pub fn original_bytes(&self) -> &[u8] {
        &self.shared.original.bytes
    }

    /// The key of the node `id` of the part as read ([`XmlPart::original`]).
    #[must_use]
    pub fn key(&self, id: NodeId) -> NodeKey {
        self.shared.original.key(id)
    }

    /// The node of the part as read that has the key `key`, or `None` for a new node.
    #[must_use]
    pub fn original_node(&self, key: NodeKey) -> Option<NodeId> {
        let id = u32::try_from(key.0).ok()?;
        ((id as usize) < self.original().nodes.len()).then_some(NodeId(id))
    }

    /// The current version of the edits, to keep for [`XmlPart::restore`].
    #[must_use]
    pub const fn root(&self) -> &XmlRoot {
        &self.root
    }

    /// Makes `root`, a version of this part kept from [`XmlPart::root`], the current version.
    ///
    /// # Errors
    ///
    /// Returns [`Error::OtherPart`] for a version of another part.
    pub fn restore(&mut self, root: XmlRoot) -> Result<(), Error> {
        if !std::ptr::eq(root.part.as_ptr(), Arc::as_ptr(&self.shared)) {
            return Err(Error::OtherPart);
        }
        self.root = root;
        Ok(())
    }

    /// Whether the current version differs from the part as read in any node.
    #[must_use]
    pub const fn is_edited(&self) -> bool {
        !self.root.entries.is_empty()
    }

    /// The root element.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoRoot`] when the part has no element at the top level.
    pub fn root_element(&self) -> Result<NodeKey, Error> {
        self.original().root().map(|id| self.key(id))
    }

    /// The element that holds `key` in the current version; `None` for a node at the top, a
    /// removed node and a key of no node.
    #[must_use]
    pub fn parent(&self, key: NodeKey) -> Option<NodeKey> {
        match self.view(key)?.place {
            Place::Child(parent) => Some(parent),
            Place::Top | Place::Detached => None,
        }
    }

    /// The children of `key` in the current version, in order.
    #[must_use]
    pub fn children(&self, key: NodeKey) -> ChildKeys<'_> {
        let inner = match self.view(key) {
            Some(view) => match view.element_edit().and_then(|edit| edit.children.as_ref()) {
                Some(children) => ChildKeysInner::Edited(children.iter()),
                None => ChildKeysInner::Source(
                    view.source,
                    view.source.document.children(view.id).iter(),
                ),
            },
            None => ChildKeysInner::Source(&self.shared.original, [].iter()),
        };
        ChildKeys { inner }
    }

    /// The children of `key` in the current version as a [`ChildList`], to compare with its
    /// children in another version; `None` for a key that is no node of the part.
    #[must_use]
    pub fn child_list(&self, key: NodeKey) -> Option<ChildList> {
        let view = self.view(key)?;
        let children = match view.element_edit().and_then(|edit| edit.children.as_ref()) {
            Some(children) => children.clone(),
            None => Children::of_source(view.source, view.id),
        };
        Some(ChildList(children))
    }

    /// The number of children of `key` in the current version.
    #[must_use]
    pub fn child_count(&self, key: NodeKey) -> usize {
        self.view(key).map_or(0, |view| {
            view.element_edit()
                .and_then(|edit| edit.children.as_ref())
                .map_or_else(
                    || view.source.document.children(view.id).len(),
                    Children::len,
                )
        })
    }

    /// The child of `key` at `index` in the current version.
    #[must_use]
    pub fn child(&self, key: NodeKey, index: usize) -> Option<NodeKey> {
        let view = self.view(key)?;
        match view.element_edit().and_then(|edit| edit.children.as_ref()) {
            Some(children) => children.get(index),
            None => view
                .source
                .document
                .children(view.id)
                .get(index)
                .map(|id| view.source.key(*id)),
        }
    }

    /// The name of the element `key`; `None` for another node.
    #[must_use]
    pub fn name(&self, key: NodeKey) -> Option<ResolvedName<'_>> {
        let view = self.view(key)?;
        let element = view.source.document.element(view.id)?;
        Some(ResolvedName {
            prefix: element.name.prefix,
            local: element.name.local,
            namespace: element
                .name
                .namespace
                .map(|id| view.source.document.namespace_uri(id)),
        })
    }

    /// Whether `key` is an element with this namespace URI and local name.
    #[must_use]
    pub fn is(&self, key: NodeKey, namespace: &str, local: &str) -> bool {
        self.name(key)
            .is_some_and(|name| name.local == local && name.namespace == Some(namespace))
    }

    /// The text of the text node `key` in the current version; `None` for another node.
    #[must_use]
    pub fn text(&self, key: NodeKey) -> Option<Cow<'_, str>> {
        let view = self.view(key)?;
        let source = view.source.document.text(view.id)?;
        Some(match view.edit {
            Edit::Text(pieces) => Cow::Owned(text::text_of(pieces, source)),
            Edit::None | Edit::Element(_) => Cow::Borrowed(source),
        })
    }

    /// Where the node `key` of the part as read lay in its bytes ([`Document::span`]), as it
    /// was read: edits change no span. `None` for a new node.
    #[must_use]
    pub fn source_span(&self, key: NodeKey) -> Option<Range<usize>> {
        self.original_node(key)
            .map(|id| self.shared.original.span(id))
    }

    /// A node of the current version.
    fn view(&self, key: NodeKey) -> Option<NodeView<'_>> {
        crate::work::visited();
        if let Some(entry) = self.root.entries.get(key.0) {
            return Some(NodeView {
                source: &entry.source,
                id: entry.id,
                place: entry.place,
                edit: &entry.edit,
                changed: entry.changed,
            });
        }
        let id = self.original_node(key)?;
        let parent = self.shared.parents().get(id.0 as usize).copied();
        Some(NodeView {
            source: &self.shared.original,
            id,
            place: match parent {
                Some(parent) if parent != u32::MAX => Place::Child(NodeKey(u64::from(parent))),
                _ => Place::Top,
            },
            edit: &NO_EDIT,
            changed: false,
        })
    }

    /// Whether `key` stands in the tree of the current version.
    fn attached(&self, key: NodeKey) -> bool {
        let mut at = key;
        for _ in 0..=self.shared.limits.max_depth.saturating_add(1) {
            match self.view(at).map(|view| view.place) {
                Some(Place::Top) => return true,
                Some(Place::Child(parent)) => at = parent,
                Some(Place::Detached) | None => return false,
            }
        }
        false
    }

    /// The element `key` of the current version's tree.
    fn attached_element(&self, key: NodeKey) -> Result<NodeView<'_>, Error> {
        self.view(key)
            .filter(|view| view.is_element() && self.attached(key))
            .ok_or(Error::NoSuchNode)
    }

    /// Sets the entry of `key` and marks each ancestor that is not yet marked as changed.
    fn store(&mut self, key: NodeKey, entry: Entry) {
        let mut parent = match entry.place {
            Place::Child(parent) if entry.changed => Some(parent),
            _ => None,
        };
        self.root.entries.insert(key.0, entry);
        while let Some(at) = parent {
            let Some(view) = self.view(at) else { break };
            if view.changed {
                break;
            }
            let mut entry = view.entry();
            entry.changed = true;
            parent = match entry.place {
                Place::Child(next) => Some(next),
                Place::Top | Place::Detached => None,
            };
            self.root.entries.insert(at.0, entry);
        }
    }

    /// The entry of `key` with its element edit, which `change` changes, stored.
    fn change_element(&mut self, key: NodeKey, change: impl FnOnce(&mut ElementEdit)) {
        let Some(view) = self.view(key) else { return };
        let mut edit = view.element_edit().cloned().unwrap_or_default();
        change(&mut edit);
        let mut entry = view.entry();
        entry.edit = Edit::Element(Arc::new(edit));
        entry.changed = true;
        self.store(key, entry);
    }

    /// The children of `key` as a sequence to change.
    fn edited_children(&self, key: NodeKey) -> Children {
        self.view(key).map_or_else(
            || Children::of_source(&self.shared.original, NodeId(0)),
            |view| {
                view.element_edit()
                    .and_then(|edit| edit.children.clone())
                    .unwrap_or_else(|| Children::of_source(view.source, view.id))
            },
        )
    }

    /// Sets the place of `key`.
    fn set_place(&mut self, key: NodeKey, place: Place) {
        if let Some(view) = self.view(key) {
            let mut entry = view.entry();
            entry.place = place;
            self.root.entries.insert(key.0, entry);
        }
    }
}

impl Shared {
    fn parents(&self) -> &[u32] {
        self.parents.get_or_init(|| {
            let document = &self.original.document;
            let mut parents = vec![u32::MAX; document.nodes.len()];
            for (index, node) in document.nodes.iter().enumerate() {
                let parent = u32::try_from(index).unwrap_or(u32::MAX);
                for child in document
                    .children_pool
                    .get(node.children.bounds())
                    .unwrap_or(&[])
                {
                    if let Some(slot) = parents.get_mut(child.0 as usize) {
                        *slot = parent;
                    }
                }
            }
            parents
        })
    }

    /// Keys for `count` new nodes, the first of them.
    fn take_keys(&self, count: usize) -> u64 {
        self.next_key
            .fetch_add(u64::try_from(count).unwrap_or(u64::MAX), Ordering::Relaxed)
    }
}
