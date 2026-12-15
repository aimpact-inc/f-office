//! XML tree for Office Open XML parts.
//!
//! The tree keeps every element, attribute, namespace prefix and comment, and the markup that
//! no format crate reads, including `mc:AlternateContent`, so that a format crate reads what it
//! knows and passes over the rest. It is not lossless, and nothing writes it back: text takes
//! XML's normalization of line ends, with its character and entity references resolved and its
//! CDATA sections joined to it; attribute values take XML's attribute-value normalization; and
//! the XML declaration and processing instructions keep only their place. Each node keeps
//! where its markup lies in the parsed bytes ([`Document::span`]), so that an edit replaces
//! those bytes and keeps every other byte of the part; new XML for an edit is parsed with the
//! namespace declarations of its place ([`Document::parse_fragment`]), with its text written by [`escaped`], and two nodes compare as
//! written or by meaning ([`Document::same_tree`]). Typed views in the
//! format crates read from this tree. The reader refuses a `DOCTYPE` and limits the
//! nesting depth and the number of nodes. A namespace prefix without a declaration does not
//! stop the reader: the tree lists it ([`Document::undeclared_prefixes`]), so that a format
//! crate can warn of it. The tables of the enumerations ([`enumeration`]) are the names that
//! the format crates read the values of such a type through.

mod compare;
pub mod enumeration;
mod escape;
mod fragment;
mod part;
#[cfg(test)]
mod span_tests;
mod stream;
mod work;

pub use compare::Equality;
pub use escape::{empty_element, escaped, qualified};
pub use fragment::Fragment;
pub use part::{
    ChildChanges, ChildKeys, ChildList, NodeKey, ResolvedAttribute, ResolvedName, XmlPart, XmlRoot,
};
pub use stream::{CROSS_BLOCK_ELEMENTS, StreamedBody, scan_body_children};
#[cfg(feature = "work-counters")]
pub use work::{XmlWork, xml_work};

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesDecl, BytesRef, BytesStart, Event};
use quick_xml::name::{QName, ResolveResult};
use quick_xml::reader::NsReader;

/// Limits that protect the reader against hostile input. Start from [`Limits::default`] and set
/// the limits that differ, so that a new limit breaks no caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// The deepest element nesting allowed.
    pub max_depth: usize,
    /// The most nodes allowed in one document.
    pub max_nodes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_depth: 256,
            max_nodes: 4_000_000,
        }
    }
}

impl Limits {
    /// Limits tuned for memory-constrained devices such as phones and browser tabs.
    #[must_use]
    pub const fn mobile() -> Self {
        Self {
            max_depth: 128,
            max_nodes: 500_000,
        }
    }
}

/// Why a part could not be read, or a node's span or a fragment not given.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The XML is not well formed.
    Syntax(String),
    /// The part has a `DOCTYPE`, which Office Open XML never uses.
    DocType,
    /// The nesting is deeper than [`Limits::max_depth`].
    TooDeep,
    /// The part has more nodes than [`Limits::max_nodes`].
    TooManyNodes,
    /// The part has no root element.
    NoRoot,
    /// The part has more bytes than a span can count, `u32::MAX`.
    TooLarge,
    /// The part is not in UTF-8, as its byte order mark or its XML declaration says: the
    /// encoding that it names. Its spans are not given ([`Document::span`]), because bytes in
    /// UTF-8 in their place would garble it.
    NotUtf8(String),
    /// The document has no such node.
    NoSuchNode,
    /// A fragment uses a namespace prefix that neither it nor the declarations in scope
    /// declare ([`Document::parse_fragment`]).
    UndeclaredPrefix(String),
    /// An edit of an [`XmlPart`] names a child or a range of text past the end, or a range of
    /// text off the boundaries of its characters.
    OutOfRange,
    /// New text or a new attribute value holds a character that XML 1.0 cannot hold.
    NotXmlCharacter(char),
    /// An attribute edit names a namespace declaration, which the part keeps as it was written.
    NamespaceDeclaration,
    /// A new attribute of this namespace URI has no prefix that binds the namespace at its
    /// element.
    UnboundNamespace(String),
    /// A version of another part ([`XmlPart::restore`]).
    OtherPart,
    /// A node would move into itself or below itself ([`XmlPart::move_node`]).
    MoveIntoItself,
    /// The document was made from a version of an [`XmlPart`] ([`XmlPart::document_of`]), not
    /// parsed from bytes, so its nodes have no spans.
    NoSpans,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(message) => write!(f, "malformed XML: {message}"),
            Self::DocType => f.write_str("XML with a DOCTYPE is not allowed"),
            Self::TooDeep => f.write_str("XML nesting is too deep"),
            Self::TooManyNodes => f.write_str("XML has too many nodes"),
            Self::NoRoot => f.write_str("XML has no root element"),
            Self::TooLarge => f.write_str("XML part is larger than 4 GiB"),
            Self::NotUtf8(encoding) => write!(f, "XML part is in {encoding}, not in UTF-8"),
            Self::NoSuchNode => f.write_str("XML document has no such node"),
            Self::UndeclaredPrefix(prefix) => {
                write!(
                    f,
                    "XML fragment uses the prefix {prefix} without a declaration"
                )
            }
            Self::OutOfRange => {
                f.write_str("XML edit names a place past the end or inside a character")
            }
            Self::NotXmlCharacter(ch) => {
                write!(f, "XML cannot hold the character U+{:04X}", u32::from(*ch))
            }
            Self::NamespaceDeclaration => f.write_str("XML edit names a namespace declaration"),
            Self::UnboundNamespace(uri) => {
                write!(f, "no prefix binds the namespace {uri} at the element")
            }
            Self::OtherPart => f.write_str("XML version belongs to another part"),
            Self::MoveIntoItself => f.write_str("XML node cannot move into itself"),
            Self::NoSpans => f.write_str("XML document was not parsed from bytes and has no spans"),
        }
    }
}

impl std::error::Error for Error {}

/// A node in a [`Document`]. The order of two nodes is the order in which the document made
/// them: for a parsed document, and for one that [`XmlPart::document_of`] made, the order of
/// their start in the markup, which [`Document::set_children`] does not change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(u32);

/// A namespace URI interned in a [`Document`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NamespaceId(u32);

/// Byte range into [`Document::strings`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
struct StrSpan {
    start: u32,
    len: u32,
}

impl StrSpan {
    const EMPTY: Self = Self { start: 0, len: 0 };

    fn slice(self, buf: &str) -> &str {
        let start = self.start as usize;
        let end = start.saturating_add(self.len as usize);
        buf.get(start..end).unwrap_or("")
    }
}

/// Contiguous element range into an arena `Vec` (`children_pool` or `attrs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
struct SliceRange {
    start: u32,
    len: u32,
}

impl SliceRange {
    const EMPTY: Self = Self { start: 0, len: 0 };

    fn bounds(self) -> std::ops::Range<usize> {
        let start = self.start as usize;
        start..start.saturating_add(self.len as usize)
    }
}

/// An element or attribute name borrowed from a [`Document`]'s string arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Name<'a> {
    /// The prefix as written in the part, if any.
    pub prefix: Option<&'a str>,
    /// The local name.
    pub local: &'a str,
    /// The namespace that the prefix resolves to, if any: `None` for a name without a prefix
    /// outside a default namespace, and for a prefix without a declaration
    /// ([`Document::undeclared_prefixes`]).
    pub namespace: Option<NamespaceId>,
}

/// One attribute of an element borrowed from a [`Document`]'s arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Attribute<'a> {
    /// The attribute name.
    pub name: Name<'a>,
    /// The value, with entity references resolved.
    pub value: &'a str,
}

/// Zero-copy view of an element's attributes stored contiguously in a [`Document`]'s arena.
#[derive(Clone, Copy, Debug)]
pub struct Attrs<'a> {
    strings: &'a str,
    attrs: &'a [ArenaAttr],
}

impl<'a> Attrs<'a> {
    /// Returns the number of attributes on this element.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.attrs.len()
    }

    /// Returns `true` when this element has no attributes.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.attrs.is_empty()
    }

    /// Returns an iterator over the element's attributes in document order.
    #[must_use]
    pub const fn iter(&self) -> AttrsIter<'a> {
        AttrsIter {
            strings: self.strings,
            attrs: self.attrs,
        }
    }

    /// Returns the attribute at `index`, or `None` if out of bounds.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<Attribute<'a>> {
        self.attrs.get(index).map(|attr| attr.view(self.strings))
    }
}

/// Iterator over an element's attributes in document order ([`Attrs::iter`]).
#[derive(Clone, Debug)]
pub struct AttrsIter<'a> {
    strings: &'a str,
    attrs: &'a [ArenaAttr],
}

impl<'a> Iterator for AttrsIter<'a> {
    type Item = Attribute<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let (first, rest) = self.attrs.split_first()?;
        self.attrs = rest;
        Some(first.view(self.strings))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.attrs.len(), Some(self.attrs.len()))
    }
}

impl DoubleEndedIterator for AttrsIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        let (last, rest) = self.attrs.split_last()?;
        self.attrs = rest;
        Some(last.view(self.strings))
    }
}

impl ExactSizeIterator for AttrsIter<'_> {}

impl<'a> IntoIterator for Attrs<'a> {
    type Item = Attribute<'a>;
    type IntoIter = AttrsIter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &Attrs<'a> {
    type Item = Attribute<'a>;
    type IntoIter = AttrsIter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl PartialEq for Attrs<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl Eq for Attrs<'_> {}

/// An element with its attributes, borrowed zero-copy from a [`Document`]'s arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Element<'a> {
    /// The element name.
    pub name: Name<'a>,
    /// The attributes in document order, including namespace declarations.
    pub attributes: Attrs<'a>,
}

/// What a node holds, borrowed zero-copy from a [`Document`]'s arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind<'a> {
    /// An element.
    Element(Element<'a>),
    /// Character data, with entity references resolved.
    Text(&'a str),
    /// A comment, a processing instruction or the XML declaration, kept as written.
    Other(&'a str),
}

/// Compact flat attribute entry stored in [`Document::attrs`].
#[derive(Clone, Copy, Debug)]
struct ArenaAttr {
    prefix: Option<StrSpan>,
    local: StrSpan,
    namespace: Option<NamespaceId>,
    value: StrSpan,
    /// Where the attribute stands in the parsed bytes; `None` for one that
    /// [`Document::set_attribute`] added.
    place: Option<AttrPlace>,
}

/// Where a parsed attribute stands in the parsed bytes: the offset of the white space before its
/// name, and the span of its value between the quotes.
#[derive(Clone, Copy, Debug)]
struct AttrPlace {
    start: u32,
    value: Span,
}

/// Where an attribute of an element stands in the parsed bytes ([`Document::attribute_span`]).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AttributeSpan {
    /// From the white space before the attribute's name to the byte after its closing quote:
    /// the bytes whose removal removes the attribute and leaves the tag well formed.
    pub whole: std::ops::Range<usize>,
    /// Its value between the quotes, as written, with its references not resolved.
    pub value: std::ops::Range<usize>,
}

impl ArenaAttr {
    fn view<'a>(&self, strings: &'a str) -> Attribute<'a> {
        Attribute {
            name: Name {
                prefix: self.prefix.map(|span| span.slice(strings)),
                local: self.local.slice(strings),
                namespace: self.namespace,
            },
            value: self.value.slice(strings),
        }
    }
}

/// Compact flat node payload stored in [`Document::nodes`].
#[derive(Clone, Copy, Debug)]
enum ArenaKind {
    Element {
        prefix: Option<StrSpan>,
        local: StrSpan,
        namespace: Option<NamespaceId>,
        attrs: SliceRange,
    },
    Text(StrSpan),
    Other(StrSpan),
}

#[derive(Clone, Copy, Debug)]
struct Node {
    kind: ArenaKind,
    children: SliceRange,
    /// The namespace declarations in scope at an element: those of the nearest element, the
    /// element itself or an ancestor, that declares a namespace. `None` for other nodes and for
    /// an element with no declaration in scope.
    scope: Option<ScopeId>,
    /// Where the node's markup lies in the parsed bytes ([`Document::span`]).
    span: Span,
    /// The offset after the last byte of an element's start tag ([`Document::start_tag_span`]);
    /// the end of the span for other nodes.
    start_tag_end: u32,
}

/// Where a node's markup lies in the parsed bytes: the offset of its first byte and the offset
/// after its last.
#[derive(Clone, Copy, Debug, Default)]
struct Span {
    start: u32,
    end: u32,
}

/// The place of a [`Scope`] in the document's list of them.
#[derive(Clone, Copy, Debug)]
struct ScopeId(u32);

/// The namespace declarations of one element, with the scope of the nearest ancestor that
/// declares a namespace: the prefixes in scope at the element and at each descendant that
/// declares none.
#[derive(Clone, Debug)]
struct Scope {
    /// The scope outside this one, if any.
    outer: Option<ScopeId>,
    /// Each prefix that the element declares, `""` for the default namespace, with the namespace
    /// that it binds, after the aliases of the parse.
    bindings: Vec<(String, NamespaceId)>,
}

/// The byte order mark of UTF-8.
const UTF8_MARK: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// The namespace that the prefix `xml` is bound to by definition (Namespaces in XML 1.0, 3).
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";

/// A parsed XML part stored in flat contiguous arenas (nodes, child indices, attributes, and a
/// single UTF-8 string buffer with interned tag and attribute names).
#[derive(Clone, Debug)]
pub struct Document {
    nodes: Vec<Node>,
    children_pool: Vec<NodeId>,
    attrs: Vec<ArenaAttr>,
    strings: String,
    top: Vec<NodeId>,
    namespaces: Vec<String>,
    scopes: Vec<Scope>,
    undeclared_prefixes: Vec<String>,
    /// The encoding that the part's byte order mark or XML declaration names when it is not
    /// UTF-8, and `None` for a part in UTF-8.
    encoding: Option<String>,
    /// The key of each node by its [`NodeId`], for a document made from a version of an
    /// [`XmlPart`] ([`XmlPart::document_of`]), which has no spans; `None` for a parsed document.
    keys: Option<std::sync::Arc<[NodeKey]>>,
}

impl Document {
    /// Parses a part.
    ///
    /// # Errors
    ///
    /// Returns an error when the XML is malformed, has a `DOCTYPE`, or breaks a limit.
    pub fn parse(bytes: &[u8], limits: &Limits) -> Result<Self, Error> {
        Builder::new(*limits, &[]).run(bytes)
    }

    /// Parses a part and resolves each namespace URI on the left of an alias pair to the URI
    /// on the right, so that two spellings of one vocabulary read the same. The namespace
    /// declarations stay in the element attributes as written.
    ///
    /// # Errors
    ///
    /// Returns an error when the XML is malformed, has a `DOCTYPE`, or breaks a limit.
    pub fn parse_with_aliases(
        bytes: &[u8],
        limits: &Limits,
        aliases: &[(&str, &str)],
    ) -> Result<Self, Error> {
        Builder::new(*limits, aliases).run(bytes)
    }

    /// Returns the root element.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoRoot`] when the document has no element at the top level.
    pub fn root(&self) -> Result<NodeId, Error> {
        self.top
            .iter()
            .copied()
            .find(|id| self.element(*id).is_some())
            .ok_or(Error::NoRoot)
    }

    /// Returns what a node holds.
    #[must_use]
    pub fn kind(&self, id: NodeId) -> Option<NodeKind<'_>> {
        let node = self.node(id)?;
        Some(match node.kind {
            ArenaKind::Element {
                prefix,
                local,
                namespace,
                attrs,
            } => NodeKind::Element(Element {
                name: Name {
                    prefix: prefix.map(|span| span.slice(&self.strings)),
                    local: local.slice(&self.strings),
                    namespace,
                },
                attributes: Attrs {
                    strings: &self.strings,
                    attrs: self.attrs.get(attrs.bounds()).unwrap_or(&[]),
                },
            }),
            ArenaKind::Text(span) => NodeKind::Text(span.slice(&self.strings)),
            ArenaKind::Other(span) => NodeKind::Other(span.slice(&self.strings)),
        })
    }

    /// Returns the element at a node, or `None` for other nodes.
    #[must_use]
    pub fn element(&self, id: NodeId) -> Option<Element<'_>> {
        match self.kind(id)? {
            NodeKind::Element(element) => Some(element),
            NodeKind::Text(_) | NodeKind::Other(_) => None,
        }
    }

    /// Returns the text at a node, or `None` for other nodes.
    #[must_use]
    pub fn text(&self, id: NodeId) -> Option<&str> {
        match self.node(id)?.kind {
            ArenaKind::Text(span) => Some(span.slice(&self.strings)),
            ArenaKind::Element { .. } | ArenaKind::Other(_) => None,
        }
    }

    /// Returns the children of a node in document order.
    #[must_use]
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        self.node(id)
            .and_then(|node| self.children_pool.get(node.children.bounds()))
            .unwrap_or(&[])
    }

    /// Returns the child elements of a node in document order.
    pub fn child_elements(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.children(id)
            .iter()
            .copied()
            .filter(|child| self.element(*child).is_some())
    }

    /// Replaces the children of a node, in document order. The new children are nodes of this
    /// document, so that an edit can drop, keep and move nodes; a node that no parent lists any
    /// more drops out of the tree. Nothing changes for a node that the document lacks.
    pub fn set_children(&mut self, id: NodeId, children: Vec<NodeId>) {
        if self.nodes.get(id.0 as usize).is_none() {
            return;
        }
        let range = if children.is_empty() {
            SliceRange::EMPTY
        } else {
            let start = u32::try_from(self.children_pool.len()).unwrap_or(u32::MAX);
            let len = u32::try_from(children.len()).unwrap_or(u32::MAX);
            self.children_pool.extend(children);
            SliceRange { start, len }
        };
        if let Some(node) = self.nodes.get_mut(id.0 as usize) {
            node.children = range;
        }
    }

    /// Sets an attribute of an element, so that an edit can leave a note on it: the value of
    /// an attribute with this namespace URI and local name changes, or the attribute is added.
    /// Pass `None` as the namespace for an unprefixed attribute. Nothing changes for a node that
    /// is no element.
    pub fn set_attribute(&mut self, id: NodeId, namespace: Option<&str>, local: &str, value: &str) {
        let namespace = namespace.map(|uri| {
            let index = self.namespaces.iter().position(|known| known == uri);
            NamespaceId(
                u32::try_from(index.unwrap_or_else(|| {
                    self.namespaces.push(uri.to_owned());
                    self.namespaces.len() - 1
                }))
                .unwrap_or(u32::MAX),
            )
        });
        let Some(ArenaKind::Element { attrs, .. }) =
            self.nodes.get(id.0 as usize).map(|node| node.kind)
        else {
            return;
        };
        let bounds = attrs.bounds();
        let existing_index = self.attrs.get(bounds.clone()).and_then(|slice| {
            slice
                .iter()
                .position(|attr| {
                    attr.namespace == namespace && attr.local.slice(&self.strings) == local
                })
                .map(|offset| bounds.start + offset)
        });
        let value_span = push_str_arena(&mut self.strings, value);
        if let Some(idx) = existing_index {
            if let Some(attr) = self.attrs.get_mut(idx) {
                attr.value = value_span;
            }
            return;
        }
        let local_span = push_str_arena(&mut self.strings, local);
        let new_start = u32::try_from(self.attrs.len()).unwrap_or(u32::MAX);
        let old_len = bounds.len();
        self.attrs.reserve(old_len + 1);
        for idx in bounds {
            if let Some(&copied) = self.attrs.get(idx) {
                self.attrs.push(copied);
            }
        }
        self.attrs.push(ArenaAttr {
            prefix: None,
            local: local_span,
            namespace,
            value: value_span,
            place: None,
        });
        let new_range = SliceRange {
            start: new_start,
            len: u32::try_from(old_len + 1).unwrap_or(u32::MAX),
        };
        if let Some(Node {
            kind: ArenaKind::Element { attrs, .. },
            ..
        }) = self.nodes.get_mut(id.0 as usize)
        {
            *attrs = new_range;
        }
    }

    /// Removes every attribute whose resolved namespace URI equals `namespace` from every element
    /// in the document, ensuring internal annotation namespaces cannot be forged by parsed input
    /// XML.
    pub fn strip_namespace_attributes(&mut self, namespace: &str) {
        let Some(ns_idx) = self.namespaces.iter().position(|uri| uri == namespace) else {
            return;
        };
        let Ok(ns_u32) = u32::try_from(ns_idx) else {
            return;
        };
        let target = Some(NamespaceId(ns_u32));
        for node in &mut self.nodes {
            let ArenaKind::Element { attrs, .. } = &mut node.kind else {
                continue;
            };
            let bounds = attrs.bounds();
            let has_match = self
                .attrs
                .get(bounds.clone())
                .is_some_and(|slice| slice.iter().any(|attr| attr.namespace == target));
            if !has_match {
                continue;
            }
            let new_start = u32::try_from(self.attrs.len()).unwrap_or(u32::MAX);
            let mut kept = 0usize;
            for idx in bounds {
                if let Some(&attr) = self.attrs.get(idx)
                    && attr.namespace != target
                {
                    self.attrs.push(attr);
                    kept += 1;
                }
            }
            *attrs = if kept == 0 {
                SliceRange::EMPTY
            } else {
                SliceRange {
                    start: new_start,
                    len: u32::try_from(kept).unwrap_or(u32::MAX),
                }
            };
        }
    }

    /// Returns the namespace prefixes that the part uses on an element or an attribute without
    /// a declaration in scope, which XML's namespaces forbid, each once in the order of its
    /// first use. `xml` and `xmlns` need no declaration. Such a name keeps its prefix and has
    /// no namespace: an element of it is none that [`Document::is`] or [`Document::child`]
    /// finds, and an attribute of it reads as an attribute without a prefix.
    #[must_use]
    pub fn undeclared_prefixes(&self) -> &[String] {
        &self.undeclared_prefixes
    }

    /// Returns the namespace that the prefix `prefix` (`""` for the default namespace) is
    /// bound to at the element `id`: by the nearest declaration of the element or of an
    /// ancestor, as the part was parsed, after the aliases of [`Document::parse_with_aliases`].
    /// The prefix `xml` is bound as XML defines it. `None` for a prefix that no declaration in
    /// scope binds, for a declaration of the empty name, and for a node that is no element.
    /// A format crate reads a prefix in an attribute's value through it, such as the namespaces
    /// that a choice of alternate content requires.
    #[must_use]
    pub fn prefix_namespace(&self, id: NodeId, prefix: &str) -> Option<&str> {
        self.element(id)?;
        if prefix == "xml" {
            return Some(XML_NAMESPACE);
        }
        let mut scope = self.node(id)?.scope;
        while let Some(ScopeId(index)) = scope {
            let found = self.scopes.get(index as usize)?;
            if let Some((_, namespace)) = found.bindings.iter().find(|(name, _)| name == prefix) {
                let uri = self.namespace_uri(*namespace);
                return (!uri.is_empty()).then_some(uri);
            }
            scope = found.outer;
        }
        None
    }

    /// Returns where a node's markup lies in the bytes that were parsed, as offsets into those
    /// bytes, before any normalization: an element from the `<` of its start tag to the byte
    /// after the `>` of its end tag or of its empty tag; a text node from its first byte to the
    /// byte after its last, with the character and entity references and the CDATA sections
    /// that it joins; and a comment, a processing instruction or the XML declaration as
    /// written. A span keeps the bytes as parsed: [`Document::set_children`] does not change
    /// it. Replacing the bytes of a span replaces the node in the part, so that an edit keeps
    /// every other byte as it was.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotUtf8`] when the part is not in UTF-8, [`Error::NoSpans`] for a
    /// document made from a version of an [`XmlPart`], and [`Error::NoSuchNode`] for a node that
    /// the document lacks.
    pub fn span(&self, id: NodeId) -> Result<std::ops::Range<usize>, Error> {
        self.check_spans()?;
        let span = self.node(id).ok_or(Error::NoSuchNode)?.span;
        Ok(span.start as usize..span.end as usize)
    }

    /// Whether the document gives spans: a part in UTF-8 that was parsed from bytes.
    fn check_spans(&self) -> Result<(), Error> {
        if let Some(encoding) = &self.encoding {
            return Err(Error::NotUtf8(encoding.clone()));
        }
        if self.keys.is_some() {
            return Err(Error::NoSpans);
        }
        Ok(())
    }

    /// The key of the node `id` in the [`XmlPart`] whose version this document was made from
    /// ([`XmlPart::document_of`]); `None` for a parsed document and a node that it lacks.
    #[must_use]
    pub fn key(&self, id: NodeId) -> Option<NodeKey> {
        self.keys.as_ref()?.get(id.0 as usize).copied()
    }

    /// Returns where the start tag of the element `id` lies in the parsed bytes, as
    /// [`Document::span`] gives spans: from its `<` to the byte after its `>`, after the `/>` of
    /// an empty-element tag.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotUtf8`] when the part is not in UTF-8, [`Error::NoSpans`] for a
    /// document made from a version of an [`XmlPart`], and [`Error::NoSuchNode`] for a node that
    /// the document lacks or that is no element.
    pub fn start_tag_span(&self, id: NodeId) -> Result<std::ops::Range<usize>, Error> {
        self.check_spans()?;
        let node = self.node(id).ok_or(Error::NoSuchNode)?;
        if !matches!(node.kind, ArenaKind::Element { .. }) {
            return Err(Error::NoSuchNode);
        }
        Ok(node.span.start as usize..node.start_tag_end as usize)
    }

    /// Returns where the attribute at `index` of the element `id`, in the order of
    /// [`Element::attributes`] (namespace declarations included), stands in the parsed bytes,
    /// as [`Document::span`] gives spans.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotUtf8`] when the part is not in UTF-8, [`Error::NoSpans`] for a
    /// document made from a version of an [`XmlPart`], and [`Error::NoSuchNode`] for a node that
    /// the document lacks or that is no element, for an index past its attributes and for an
    /// attribute that [`Document::set_attribute`] added.
    pub fn attribute_span(&self, id: NodeId, index: usize) -> Result<AttributeSpan, Error> {
        self.check_spans()?;
        let Some(ArenaKind::Element { attrs, .. }) = self.node(id).map(|node| node.kind) else {
            return Err(Error::NoSuchNode);
        };
        let place = (attrs.bounds().nth(index))
            .and_then(|at| self.attrs.get(at))
            .and_then(|attr| attr.place)
            .ok_or(Error::NoSuchNode)?;
        let value = place.value.start as usize..place.value.end as usize;
        Ok(AttributeSpan {
            whole: place.start as usize..value.end + 1,
            value,
        })
    }

    /// Returns the elements from below the root element down to the element whose markup
    /// starts at the byte `start` of the parsed bytes ([`Document::span`]), each a child of the
    /// one before, with that element last: none for the root element itself. It finds each
    /// step by the spans of the children, so it follows the tree as it was parsed, before any
    /// [`Document::set_children`]. `None` when the document has no spans or no element starts
    /// at `start`.
    #[must_use]
    pub fn steps_to(&self, start: usize) -> Option<Vec<NodeId>> {
        self.check_spans().ok()?;
        let start = u32::try_from(start).ok()?;
        let mut at = self.root().ok()?;
        let mut steps = Vec::new();
        loop {
            let span = self.node(at)?.span;
            if span.start == start {
                return Some(steps);
            }
            if start < span.start || start >= span.end {
                return None;
            }
            // The children lie in the order of their spans, so the child that holds `start` is
            // the last that starts at it or before it.
            let children = self.children(at);
            let after = children.partition_point(|child| {
                self.node(*child)
                    .is_some_and(|node| node.span.start <= start)
            });
            at = *children.get(after.checked_sub(1)?)?;
            self.element(at)?;
            steps.push(at);
        }
    }

    /// Returns the namespace declarations in scope at the element `id`, its own among them:
    /// each prefix (`""` for the default namespace) with the URI that it binds after the
    /// aliases of the parse, from the nearest declaration of the prefix only, the element's
    /// own first and then outward. Empty for a node that is no element. A fragment that takes
    /// the place of the element's content, or of a child, is parsed with them
    /// ([`Document::parse_fragment`]).
    #[must_use]
    pub fn namespaces_in_scope(&self, id: NodeId) -> Vec<(String, String)> {
        let mut found: Vec<(String, String)> = Vec::new();
        if self.element(id).is_none() {
            return found;
        }
        let mut scope = self.node(id).and_then(|node| node.scope);
        while let Some(ScopeId(index)) = scope {
            let Some(outer) = self.scopes.get(index as usize) else {
                break;
            };
            for (prefix, namespace) in &outer.bindings {
                if found.iter().all(|(known, _)| known != prefix) {
                    found.push((prefix.clone(), self.namespace_uri(*namespace).to_owned()));
                }
            }
            scope = outer.outer;
        }
        found
    }

    /// Returns the URI of an interned namespace.
    #[must_use]
    pub fn namespace_uri(&self, id: NamespaceId) -> &str {
        self.namespaces
            .get(id.0 as usize)
            .map_or("", String::as_str)
    }

    /// Tells whether a node is an element with this namespace URI and local name.
    #[must_use]
    pub fn is(&self, id: NodeId, namespace: &str, local: &str) -> bool {
        self.element(id)
            .is_some_and(|element| self.name_is(&element.name, Some(namespace), local))
    }

    /// Returns the first child element with this namespace URI and local name.
    #[must_use]
    pub fn child(&self, id: NodeId, namespace: &str, local: &str) -> Option<NodeId> {
        self.child_elements(id)
            .find(|child| self.is(*child, namespace, local))
    }

    /// Returns an attribute value. Pass `None` as the namespace for an unprefixed attribute.
    #[must_use]
    pub fn attribute(&self, id: NodeId, namespace: Option<&str>, local: &str) -> Option<&str> {
        self.element(id)?
            .attributes
            .iter()
            .find(|attribute| self.name_is(&attribute.name, namespace, local))
            .map(|attribute| attribute.value)
    }

    /// Returns all text below a node, in document order.
    #[must_use]
    pub fn text_content(&self, id: NodeId) -> String {
        let mut out = String::new();
        self.collect_text(id, &mut out);
        out
    }

    fn collect_text(&self, id: NodeId, out: &mut String) {
        if let Some(text) = self.text(id) {
            out.push_str(text);
        }
        for child in self.children(id) {
            self.collect_text(*child, out);
        }
    }

    fn name_is(&self, name: &Name<'_>, namespace: Option<&str>, local: &str) -> bool {
        let uri = name.namespace.map(|ns| self.namespace_uri(ns));
        name.local == local && uri == namespace
    }

    fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id.0 as usize)
    }
}

/// Appends `text` to `strings` and returns its [`StrSpan`].
/// Where the attribute of the name `key` and the raw value `value`, both of the start tag `tag`,
/// stands in the parsed bytes, where the tag's span is `span`. The tag holds the bytes after its
/// `<`, and the name and value are slices of it; `None` when one is not.
fn attribute_place(tag: &str, key: &str, value: &str, span: Span) -> Option<AttrPlace> {
    let offset = |inner: *const u8, len: usize| {
        let at = inner.addr().checked_sub(tag.as_ptr().addr())?;
        (at.checked_add(len)? <= tag.len()).then_some(at)
    };
    let key_at = offset(key.as_ptr(), key.len())?;
    let value_at = offset(value.as_ptr(), value.len())?;
    let blank = tag.as_bytes().get(..key_at)?;
    let start = blank.len()
        - blank
            .iter()
            .rev()
            .take_while(|b| b.is_ascii_whitespace())
            .count();
    let after_open = span.start.checked_add(1)?;
    let at = |offset: usize| after_open.checked_add(u32::try_from(offset).ok()?);
    Some(AttrPlace {
        start: at(start)?,
        value: Span {
            start: at(value_at)?,
            end: at(value_at + value.len())?,
        },
    })
}

fn push_str_arena(strings: &mut String, text: &str) -> StrSpan {
    if text.is_empty() {
        return StrSpan::EMPTY;
    }
    let start = u32::try_from(strings.len()).unwrap_or(u32::MAX);
    let len = u32::try_from(text.len()).unwrap_or(u32::MAX);
    strings.push_str(text);
    StrSpan { start, len }
}

struct Builder {
    limits: Limits,
    nodes: Vec<Node>,
    children_pool: Vec<NodeId>,
    /// Open parent child lists (one per nesting level, reused across sibling subtrees).
    pending_children: Vec<Vec<NodeId>>,
    attrs: Vec<ArenaAttr>,
    strings: String,
    /// Interned XML tag/attribute prefixes and local names stored once in `strings`.
    interned_names: HashMap<String, StrSpan>,
    top: Vec<NodeId>,
    stack: Vec<NodeId>,
    /// The scope of each open element, in the order of `stack`.
    scope_stack: Vec<Option<ScopeId>>,
    scopes: Vec<Scope>,
    namespaces: Vec<String>,
    namespace_ids: HashMap<String, NamespaceId>,
    aliases: HashMap<String, String>,
    undeclared_prefixes: Vec<String>,
    undeclared_seen: HashSet<String>,
    /// The number of bytes before the bytes whose offsets the spans count: those of the
    /// container of a fragment ([`Document::parse_fragment`]), else 0.
    offset: u64,
    /// Constant base offset added to every node span when parsing a slice of a larger part.
    base_offset: u64,
    /// The bytes of a byte order mark of UTF-8 at the start, which the reader skips and leaves
    /// out of its positions.
    skipped: u64,
    /// The encoding that the part names when it is not UTF-8.
    encoding: Option<String>,
}

impl Builder {
    fn new(limits: Limits, aliases: &[(&str, &str)]) -> Self {
        Self {
            limits,
            nodes: Vec::new(),
            children_pool: Vec::new(),
            pending_children: Vec::new(),
            attrs: Vec::new(),
            strings: String::new(),
            interned_names: HashMap::new(),
            top: Vec::new(),
            stack: Vec::new(),
            scope_stack: Vec::new(),
            scopes: Vec::new(),
            namespaces: Vec::new(),
            namespace_ids: HashMap::new(),
            aliases: aliases
                .iter()
                .map(|(from, to)| ((*from).to_owned(), (*to).to_owned()))
                .collect(),
            undeclared_prefixes: Vec::new(),
            undeclared_seen: HashSet::new(),
            offset: 0,
            base_offset: 0,
            skipped: 0,
            encoding: None,
        }
    }

    fn intern_name(&mut self, name: &str) -> StrSpan {
        if name.is_empty() {
            return StrSpan::EMPTY;
        }
        if let Some(&span) = self.interned_names.get(name) {
            return span;
        }
        let span = push_str_arena(&mut self.strings, name);
        self.interned_names.insert(name.to_owned(), span);
        span
    }

    fn run(mut self, bytes: &[u8]) -> Result<Document, Error> {
        work::parsed(bytes.len());
        u32::try_from(
            u64::try_from(bytes.len())
                .unwrap_or(u64::MAX)
                .saturating_add(self.base_offset),
        )
        .map_err(|_| Error::TooLarge)?;
        // A byte order mark of UTF-16 names the encoding before any declaration.
        if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
            self.encoding = Some("UTF-16".to_owned());
        }
        if bytes.starts_with(&UTF8_MARK) {
            self.skipped = UTF8_MARK.len() as u64;
        }
        let mut reader = NsReader::from_reader(bytes);
        reader.config_mut().check_end_names = true;
        let est_nodes = (bytes.len() / 64).min(self.limits.max_nodes);
        self.nodes.reserve(est_nodes);
        self.children_pool.reserve(est_nodes);
        self.attrs.reserve(est_nodes);
        self.strings.reserve(bytes.len() / 2);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            let start = self.position(&reader)?;
            let (resolved, event) = reader
                .read_resolved_event_into(&mut buf)
                .map_err(|error| Error::Syntax(error.to_string()))?;
            let namespace = self.resolve(&resolved);
            let span = Span {
                start,
                end: self.position(&reader)?,
            };
            match event {
                Event::Eof => break,
                Event::Start(tag) => {
                    let id = self.start_element(&reader, &tag, namespace, span)?;
                    self.open(id)?;
                }
                Event::Empty(tag) => {
                    self.start_element(&reader, &tag, namespace, span)?;
                }
                Event::End(_) => {
                    self.close(span.end);
                }
                other => self.leaf(other, span)?,
            }
        }
        if self.stack.is_empty() {
            Ok(Document {
                nodes: self.nodes,
                children_pool: self.children_pool,
                attrs: self.attrs,
                strings: self.strings,
                top: self.top,
                namespaces: self.namespaces,
                scopes: self.scopes,
                undeclared_prefixes: self.undeclared_prefixes,
                encoding: self.encoding,
                keys: None,
            })
        } else {
            Err(Error::Syntax("unclosed element".to_owned()))
        }
    }

    /// The offset that the reader has reached, counted from the bytes after [`Self::offset`],
    /// shifted by [`Self::base_offset`].
    fn position(&self, reader: &NsReader<&[u8]>) -> Result<u32, Error> {
        let position = (reader.buffer_position() + self.skipped)
            .saturating_sub(self.offset)
            .saturating_add(self.base_offset);
        u32::try_from(position).map_err(|_| Error::TooLarge)
    }

    fn leaf(&mut self, event: Event<'_>, span: Span) -> Result<(), Error> {
        match event {
            Event::Text(text) => self.add_text(&text.xml10_content(), span),
            Event::CData(data) => self.add_text(&data.into_inner(), span),
            Event::GeneralRef(reference) => self.add_text(&resolve_reference(&reference)?, span),
            Event::DocType(_) => Err(Error::DocType),
            Event::Comment(comment) => {
                let raw = comment.into_inner();
                let start = u32::try_from(self.strings.len()).unwrap_or(u32::MAX);
                self.strings.push_str("<!--");
                self.strings.push_str(&raw);
                self.strings.push_str("-->");
                let len = u32::try_from(self.strings.len()).unwrap_or(u32::MAX) - start;
                self.add(ArenaKind::Other(StrSpan { start, len }), span)
                    .map(|_| ())
            }
            Event::Decl(declaration) => {
                if self.encoding.is_none() {
                    self.encoding = declared_encoding(&declaration);
                }
                self.add(ArenaKind::Other(StrSpan::EMPTY), span).map(|_| ())
            }
            Event::PI(_) => self.add(ArenaKind::Other(StrSpan::EMPTY), span).map(|_| ()),
            Event::Start(_) | Event::Empty(_) | Event::End(_) | Event::Eof => Ok(()),
        }
    }

    fn resolve(&mut self, resolved: &ResolveResult<'_>) -> Option<NamespaceId> {
        match resolved {
            ResolveResult::Bound(namespace) => Some(self.intern(namespace.as_ref())),
            ResolveResult::Unbound => None,
            ResolveResult::Unknown(prefix) => {
                if self.undeclared_seen.insert(prefix.clone()) {
                    self.undeclared_prefixes.push(prefix.clone());
                }
                None
            }
        }
    }

    fn intern(&mut self, uri: &str) -> NamespaceId {
        let uri = self.aliases.get(uri).map_or(uri, String::as_str);
        if let Some(id) = self.namespace_ids.get(uri) {
            return *id;
        }
        let id = NamespaceId(u32::try_from(self.namespaces.len()).unwrap_or(u32::MAX));
        let owned = uri.to_owned();
        self.namespaces.push(owned.clone());
        self.namespace_ids.insert(owned, id);
        id
    }

    fn start_element(
        &mut self,
        reader: &NsReader<&[u8]>,
        start: &BytesStart<'_>,
        namespace: Option<NamespaceId>,
        span: Span,
    ) -> Result<NodeId, Error> {
        let (prefix, local) = self.split_name(start.name());
        let attr_start = u32::try_from(self.attrs.len()).unwrap_or(u32::MAX);
        for attribute in start.attributes() {
            let attribute = attribute.map_err(|error| Error::Syntax(error.to_string()))?;
            let (resolved, _) = reader.resolver().resolve_attribute(attribute.key);
            let attr_ns = self.resolve(&resolved);
            let (attr_prefix, attr_local) = self.split_name(attribute.key);
            let place = attribute_place(start, attribute.key.as_ref(), &attribute.value, span);
            let value = attribute
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|error| Error::Syntax(error.to_string()))?;
            let value_span = push_str_arena(&mut self.strings, &value);
            self.attrs.push(ArenaAttr {
                prefix: attr_prefix,
                local: attr_local,
                namespace: attr_ns,
                value: value_span,
                place,
            });
        }
        let attr_len = u32::try_from(self.attrs.len())
            .unwrap_or(u32::MAX)
            .saturating_sub(attr_start);
        let attrs = SliceRange {
            start: attr_start,
            len: attr_len,
        };
        let scope = self.scope_of(attrs)?;
        let id = self.add(
            ArenaKind::Element {
                prefix,
                local,
                namespace,
                attrs,
            },
            span,
        )?;
        if let Some(node) = self.nodes.get_mut(id.0 as usize) {
            node.scope = scope;
        }
        Ok(id)
    }

    fn split_name(&mut self, name: QName<'_>) -> (Option<StrSpan>, StrSpan) {
        let local = self.intern_name(name.local_name().as_ref());
        let prefix = name
            .prefix()
            .map(|prefix| self.intern_name(prefix.as_ref()));
        (prefix, local)
    }

    /// The scope of an element with the attributes `attrs`: a new scope when they declare
    /// a namespace, else the scope of the open element.
    fn scope_of(&mut self, attrs: SliceRange) -> Result<Option<ScopeId>, Error> {
        let outer = self.scope_stack.last().copied().flatten();
        let declared: Vec<(String, String)> = self
            .attrs
            .get(attrs.bounds())
            .unwrap_or(&[])
            .iter()
            .filter_map(|attribute| {
                let prefix_str = attribute.prefix.map(|span| span.slice(&self.strings));
                let local_str = attribute.local.slice(&self.strings);
                let binding_prefix = match prefix_str {
                    Some("xmlns") => local_str.to_owned(),
                    None if local_str == "xmlns" => String::new(),
                    _ => return None,
                };
                Some((
                    binding_prefix,
                    attribute.value.slice(&self.strings).to_owned(),
                ))
            })
            .collect();
        if declared.is_empty() {
            return Ok(outer);
        }
        let bindings = declared
            .into_iter()
            .map(|(prefix, uri)| (prefix, self.intern(&uri)))
            .collect();
        let id = ScopeId(u32::try_from(self.scopes.len()).map_err(|_| Error::TooManyNodes)?);
        self.scopes.push(Scope { outer, bindings });
        Ok(Some(id))
    }

    /// Adds text, joined to a text node just before it, whose span then reaches to the end of
    /// `span`.
    fn add_text(&mut self, text: &str, span: Span) -> Result<(), Error> {
        let last = self.siblings().last().copied();
        if let Some(last_id) = last
            && let Some(Node {
                kind: ArenaKind::Text(prev_span),
                ..
            }) = self.nodes.get(last_id.0 as usize).copied()
        {
            let prev_end = (prev_span.start as usize).saturating_add(prev_span.len as usize);
            let new_span = if prev_end == self.strings.len() {
                self.strings.push_str(text);
                StrSpan {
                    start: prev_span.start,
                    len: prev_span
                        .len
                        .saturating_add(u32::try_from(text.len()).unwrap_or(u32::MAX)),
                }
            } else {
                let prev_text = prev_span.slice(&self.strings).to_owned();
                let start = u32::try_from(self.strings.len()).unwrap_or(u32::MAX);
                self.strings.push_str(&prev_text);
                self.strings.push_str(text);
                let len = u32::try_from(self.strings.len()).unwrap_or(u32::MAX) - start;
                StrSpan { start, len }
            };
            if let Some(node) = self.nodes.get_mut(last_id.0 as usize) {
                node.kind = ArenaKind::Text(new_span);
                node.span.end = span.end;
            }
            return Ok(());
        }
        let text_span = push_str_arena(&mut self.strings, text);
        self.add(ArenaKind::Text(text_span), span).map(|_| ())
    }

    fn siblings(&self) -> &[NodeId] {
        let depth = self.stack.len();
        if depth == 0 {
            &self.top
        } else {
            self.pending_children
                .get(depth - 1)
                .map_or(&[], Vec::as_slice)
        }
    }

    fn add(&mut self, kind: ArenaKind, span: Span) -> Result<NodeId, Error> {
        if self.nodes.len() >= self.limits.max_nodes {
            return Err(Error::TooManyNodes);
        }
        let id = NodeId(u32::try_from(self.nodes.len()).map_err(|_| Error::TooManyNodes)?);
        self.nodes.push(Node {
            kind,
            children: SliceRange::EMPTY,
            scope: None,
            span,
            start_tag_end: span.end,
        });
        let depth = self.stack.len();
        if depth == 0 {
            self.top.push(id);
        } else if let Some(slot) = self.pending_children.get_mut(depth - 1) {
            slot.push(id);
        }
        Ok(id)
    }

    fn open(&mut self, id: NodeId) -> Result<(), Error> {
        if self.stack.len() >= self.limits.max_depth {
            return Err(Error::TooDeep);
        }
        let depth = self.stack.len();
        if depth == self.pending_children.len() {
            self.pending_children.push(Vec::new());
        } else if let Some(slot) = self.pending_children.get_mut(depth) {
            slot.clear();
        }
        self.stack.push(id);
        let scope = self.nodes.get(id.0 as usize).and_then(|node| node.scope);
        self.scope_stack.push(scope);
        Ok(())
    }

    fn close(&mut self, end: u32) {
        let Some(parent_id) = self.stack.pop() else {
            return;
        };
        let depth = self.stack.len();
        let range = if let Some(slot) = self.pending_children.get_mut(depth) {
            if slot.is_empty() {
                SliceRange::EMPTY
            } else {
                let start = u32::try_from(self.children_pool.len()).unwrap_or(u32::MAX);
                let len = u32::try_from(slot.len()).unwrap_or(u32::MAX);
                self.children_pool.extend_from_slice(slot);
                slot.clear();
                SliceRange { start, len }
            }
        } else {
            SliceRange::EMPTY
        };
        if let Some(node) = self.nodes.get_mut(parent_id.0 as usize) {
            node.span.end = end;
            node.children = range;
        }
        self.scope_stack.pop();
    }
}

/// The encoding that an XML declaration names, when it names one other than UTF-8.
fn declared_encoding(declaration: &BytesDecl<'_>) -> Option<String> {
    let name = declaration.encoding()?.ok()?;
    let utf8 = name.eq_ignore_ascii_case("utf-8") || name.eq_ignore_ascii_case("utf8");
    (!utf8).then(|| name.into_owned())
}

fn resolve_reference(reference: &BytesRef<'_>) -> Result<Cow<'static, str>, Error> {
    if let Some(ch) = reference
        .resolve_char_ref()
        .map_err(|error| Error::Syntax(error.to_string()))?
    {
        return Ok(Cow::Owned(ch.to_string()));
    }
    let name: &str = reference.as_ref();
    let text =
        predefined_entity(name).ok_or_else(|| Error::Syntax(format!("unknown entity &{name};")))?;
    Ok(Cow::Borrowed(text))
}

/// The text of the entity whose name is `name`, when it is one of the five entities that XML
/// predefines.
pub(crate) fn predefined_entity(name: &str) -> Option<&'static str> {
    match name {
        "lt" => Some("<"),
        "gt" => Some(">"),
        "amp" => Some("&"),
        "apos" => Some("'"),
        "quot" => Some("\""),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Document, Error, Limits, NodeKind};

    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

    fn parse(xml: &str) -> Result<Document, Error> {
        Document::parse(xml.as_bytes(), &Limits::default())
    }

    #[test]
    fn reads_elements_attributes_and_text() {
        let doc = parse(&format!(
            r#"<?xml version="1.0"?><w:document xmlns:w="{W}"><w:p><w:r><w:t xml:space="preserve"> a &amp; b &#x41;</w:t></w:r><w:jc w:val="both"/></w:p></w:document>"#
        ))
        .unwrap();
        let root = doc.root().unwrap();
        assert!(doc.is(root, W, "document"));
        let p = doc.child(root, W, "p").unwrap();
        let t = doc.child(doc.child(p, W, "r").unwrap(), W, "t").unwrap();
        assert_eq!(doc.text_content(t), " a & b A");
        let jc = doc.child(p, W, "jc").unwrap();
        assert_eq!(doc.attribute(jc, Some(W), "val"), Some("both"));
        assert_eq!(doc.attribute(jc, None, "val"), None);
        let element = doc.element(jc).unwrap();
        assert_eq!(element.name.prefix, Some("w"));
        assert_eq!(doc.namespace_uri(element.name.namespace.unwrap()), W);
    }

    #[test]
    fn sets_the_children_of_a_node() {
        let mut doc = parse("<a><b>x</b><c/><d/></a>").unwrap();
        let root = doc.root().unwrap();
        let [b, c, d] = [0, 1, 2].map(|i| doc.children(root)[i]);
        let x = doc.children(b)[0];
        doc.set_children(root, vec![d, x, b]);
        doc.set_children(b, Vec::new());
        assert_eq!(doc.children(root), [d, x, b]);
        assert_eq!(doc.text_content(root), "x");
        assert_eq!(doc.children(c), []);
        let mut other = parse("<a/>").unwrap();
        other.set_children(d, vec![d]);
        assert_eq!(other.children(d), []);
    }

    #[test]
    fn sets_an_attribute_of_an_element() {
        let mut doc = parse(&format!(r#"<w:r xmlns:w="{W}" w:rsidR="00AB">x</w:r>"#)).unwrap();
        let root = doc.root().unwrap();
        doc.set_attribute(root, Some("urn:note"), "change", "3");
        doc.set_attribute(root, Some(W), "rsidR", "00CD");
        doc.set_attribute(root, Some("urn:note"), "change", "4");
        assert_eq!(doc.attribute(root, Some("urn:note"), "change"), Some("4"));
        assert_eq!(doc.attribute(root, Some(W), "rsidR"), Some("00CD"));
        let text = doc.children(root)[0];
        doc.set_attribute(text, None, "a", "b");
        assert_eq!(doc.attribute(text, None, "a"), None);
    }

    #[test]
    fn keeps_unprefixed_attributes_and_comments() {
        let doc = parse(r#"<Relationships><!-- note --><Relationship Id="rId1" Target="a.xml"/></Relationships>"#).unwrap();
        let root = doc.root().unwrap();
        let rel = doc.child_elements(root).next().unwrap();
        assert_eq!(doc.attribute(rel, None, "Id"), Some("rId1"));
        let comment = doc.children(root)[0];
        assert_eq!(doc.kind(comment), Some(NodeKind::Other("<!-- note -->")));
        assert!(doc.text(comment).is_none());
        assert!(doc.element(comment).is_none());
    }

    #[test]
    fn joins_text_around_references_and_cdata() {
        let doc = parse("<a>x&lt;y<![CDATA[<z>]]>&gt;&apos;&quot;</a>").unwrap();
        let root = doc.root().unwrap();
        assert_eq!(doc.children(root).len(), 1);
        assert_eq!(doc.text_content(root), "x<y<z>>'\"");
    }

    #[test]
    fn refuses_doctype_and_unknown_entities() {
        assert_eq!(parse("<!DOCTYPE a><a/>").unwrap_err(), Error::DocType);
        assert!(matches!(parse("<a>&bogus;</a>"), Err(Error::Syntax(_))));
        assert_eq!(
            parse("<!-- only -->").unwrap().root().unwrap_err(),
            Error::NoRoot
        );
    }

    #[test]
    fn refuses_bad_nesting() {
        assert!(matches!(parse("<a><b></a>"), Err(Error::Syntax(_))));
        assert!(matches!(parse("<a>"), Err(Error::Syntax(_))));
    }

    fn undeclared() -> Document {
        parse(&format!(
            r#"<w:document xmlns:w="{W}" xml:space="preserve"><p:a q:b="1" w:c="2"/><p:d></p:d><w:e p:f="3"/></w:document>"#
        ))
        .unwrap()
    }

    #[test]
    fn lists_each_undeclared_prefix_once_and_gives_its_elements_no_namespace() {
        let doc = undeclared();
        assert_eq!(doc.undeclared_prefixes(), ["p", "q"]);
        let root = doc.root().unwrap();
        let [a, _, e] = [0, 1, 2].map(|i| doc.children(root)[i]);
        let element = doc.element(a).unwrap();
        assert_eq!(element.name.prefix, Some("p"));
        assert_eq!(element.name.namespace, None);
        assert!(doc.is(e, W, "e"));
        let declared = parse(&format!(r#"<w:a xmlns:w="{W}" xml:space="preserve"/>"#)).unwrap();
        assert_eq!(declared.undeclared_prefixes(), [] as [&str; 0]);
    }

    #[test]
    fn reads_an_attribute_of_an_undeclared_prefix_as_one_without_a_prefix() {
        let doc = undeclared();
        let root = doc.root().unwrap();
        let [a, e] = [0, 2].map(|i| doc.children(root)[i]);
        assert_eq!(doc.attribute(a, None, "b"), Some("1"));
        assert_eq!(doc.attribute(a, Some(W), "c"), Some("2"));
        assert_eq!(doc.attribute(e, None, "f"), Some("3"));
    }

    #[test]
    fn resolves_namespace_aliases() {
        let xml = r#"<s:document xmlns:s="urn:strict"><s:body s:val="1"/></s:document>"#;
        let doc =
            Document::parse_with_aliases(xml.as_bytes(), &Limits::default(), &[("urn:strict", W)])
                .unwrap();
        let root = doc.root().unwrap();
        assert!(doc.is(root, W, "document"));
        let body = doc.child(root, W, "body").unwrap();
        assert_eq!(doc.attribute(body, Some(W), "val"), Some("1"));
        let plain = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        assert!(!plain.is(plain.root().unwrap(), W, "document"));
    }

    #[test]
    fn binds_a_prefix_by_the_nearest_declaration_in_scope() {
        let doc = parse(concat!(
            r#"<a xmlns:p="urn:outer" xmlns="urn:default">"#,
            r#"<b xmlns:p="urn:inner" xmlns:q="urn:q"><c/></b><d/><e xmlns=""/>t</a>"#,
        ))
        .unwrap();
        let root = doc.root().unwrap();
        let [b, d, e, text] = [0, 1, 2, 3].map(|i| doc.children(root)[i]);
        let c = doc.children(b)[0];
        let cases = [
            (root, "p", Some("urn:outer")),
            (c, "p", Some("urn:inner")),
            (c, "q", Some("urn:q")),
            (d, "p", Some("urn:outer")),
            (d, "q", None),
            (c, "", Some("urn:default")),
            (e, "", None),
            (e, "xml", Some(super::XML_NAMESPACE)),
            (text, "p", None),
            (text, "xml", None),
        ];
        for (node, prefix, namespace) in cases {
            assert_eq!(
                doc.prefix_namespace(node, prefix),
                namespace,
                "{node:?} {prefix}"
            );
        }
    }

    #[test]
    fn binds_a_prefix_to_its_alias() {
        let xml = r#"<a xmlns:s="urn:strict"><b/></a>"#;
        let doc =
            Document::parse_with_aliases(xml.as_bytes(), &Limits::default(), &[("urn:strict", W)])
                .unwrap();
        let b = doc.children(doc.root().unwrap())[0];
        assert_eq!(doc.prefix_namespace(b, "s"), Some(W));
    }

    #[test]
    fn enforces_limits() {
        let deep = Limits {
            max_depth: 2,
            max_nodes: 100,
        };
        assert_eq!(
            Document::parse(b"<a><b><c/></b></a>", &deep).map(|_| ()),
            Ok(())
        );
        assert_eq!(
            Document::parse(b"<a><b><c></c></b></a>", &deep).unwrap_err(),
            Error::TooDeep
        );
        let few = Limits {
            max_depth: 10,
            max_nodes: 2,
        };
        assert_eq!(
            Document::parse(b"<a><b/><c/></a>", &few).unwrap_err(),
            Error::TooManyNodes
        );
    }

    #[test]
    fn errors_display() {
        for error in [
            Error::Syntax("x".into()),
            Error::DocType,
            Error::TooDeep,
            Error::TooManyNodes,
            Error::NoRoot,
        ] {
            assert_ne!(error.to_string(), "");
        }
    }
}
