//! The attributes of an element of a version, and the namespace declarations in scope at it, as
//! written: those of the source tags and the carried declarations of moved nodes.

use super::{AttributeChange, NodeKey, NodeView, ResolvedAttribute, ResolvedName, XmlPart};
use crate::{ArenaAttr, ArenaKind, Name, XML_NAMESPACE};

/// The namespace of markup compatibility (ECMA-376 Part 3), whose attributes name prefixes in
/// their values.
const MARKUP_COMPATIBILITY: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

/// The attributes of markup compatibility on any element whose values list prefixes or names
/// with prefixes (ECMA-376 Part 3, 10.1 and 10.2).
const PREFIX_LISTS: [&str; 5] = [
    "Ignorable",
    "MustUnderstand",
    "ProcessContent",
    "PreserveElements",
    "PreserveAttributes",
];

/// The prefix that a namespace declaration declares (`""` for the default namespace), or `None`
/// for another attribute.
pub(super) fn declared_prefix<'a>(name: &Name<'a>) -> Option<&'a str> {
    match (name.prefix, name.local) {
        (Some("xmlns"), local) => Some(local),
        (None, "xmlns") => Some(""),
        _ => None,
    }
}

/// The attributes of the element `view` as its source wrote them, declarations among them.
pub(super) fn source_attributes<'a>(view: &NodeView<'a>) -> &'a [ArenaAttr] {
    let document = &view.source.document;
    match document.nodes.get(view.id.0 as usize).map(|node| node.kind) {
        Some(ArenaKind::Element { attrs, .. }) => document.attrs.get(attrs.bounds()).unwrap_or(&[]),
        _ => &[],
    }
}

/// Whether the source of `view` has the attribute `namespace` and `local`.
pub(super) fn source_has(view: &NodeView<'_>, namespace: Option<&str>, local: &str) -> bool {
    let document = &view.source.document;
    source_attributes(view).iter().any(|attribute| {
        let attribute = attribute.view(&document.strings);
        declared_prefix(&attribute.name).is_none()
            && attribute.name.local == local
            && attribute
                .name
                .namespace
                .map(|id| document.namespace_uri(id))
                == namespace
    })
}

/// The change of the attribute `namespace` and `local` in `changes`.
pub(super) fn find_change<'c>(
    changes: &'c [AttributeChange],
    namespace: Option<&str>,
    local: &str,
) -> Option<&'c AttributeChange> {
    changes
        .iter()
        .find(|change| change.namespace.as_deref() == namespace && change.local == local)
}

impl XmlPart {
    /// The attributes of the element `key` in the current version, in order, other than its
    /// namespace declarations: those of its source with their changes, then the added ones.
    #[must_use]
    pub fn attributes(&self, key: NodeKey) -> Vec<ResolvedAttribute<'_>> {
        let Some(view) = self.view(key) else {
            return Vec::new();
        };
        let changes = view.element_edit().map_or(&[][..], |edit| &edit.attributes);
        let document = &view.source.document;
        let mut out = Vec::new();
        for attribute in source_attributes(&view) {
            let attribute = attribute.view(&document.strings);
            if declared_prefix(&attribute.name).is_some() {
                continue;
            }
            let namespace = attribute
                .name
                .namespace
                .map(|id| document.namespace_uri(id));
            let name = ResolvedName {
                prefix: attribute.name.prefix,
                local: attribute.name.local,
                namespace,
            };
            match find_change(changes, namespace, name.local) {
                Some(change) => out.extend(
                    change
                        .value
                        .as_deref()
                        .map(|value| ResolvedAttribute { name, value }),
                ),
                None => out.push(ResolvedAttribute {
                    name,
                    value: attribute.value,
                }),
            }
        }
        for change in changes {
            if let Some(value) = &change.value
                && !source_has(&view, change.namespace.as_deref(), &change.local)
            {
                out.push(ResolvedAttribute {
                    name: ResolvedName {
                        prefix: change.prefix.as_deref(),
                        local: &change.local,
                        namespace: change.namespace.as_deref(),
                    },
                    value,
                });
            }
        }
        out
    }

    /// The value of the attribute `namespace` and `local` of the element `key` in the current
    /// version. Pass `None` as the namespace for an unprefixed attribute.
    #[must_use]
    pub fn attribute(&self, key: NodeKey, namespace: Option<&str>, local: &str) -> Option<&str> {
        let view = self.view(key)?;
        let changes = view.element_edit().map_or(&[][..], |edit| &edit.attributes);
        if let Some(change) = find_change(changes, namespace, local) {
            return change.value.as_deref();
        }
        view.source.document.attribute(view.id, namespace, local)
    }

    /// The namespace declarations in scope at the element `key` in the current version, as
    /// written: each prefix (`""` for the default namespace) with the URI of its nearest
    /// declaration, the element's own first and then outward. New XML that takes the place of
    /// the element's content, or of a child, reads with them.
    #[must_use]
    pub fn namespaces_in_scope(&self, key: NodeKey) -> Vec<(String, String)> {
        let mut found: Vec<(String, String)> = Vec::new();
        let mut at = Some(key);
        while let Some(element) = at {
            for (prefix, uri) in self.declarations(element) {
                if found.iter().all(|(known, _)| known != prefix) {
                    found.push((prefix.to_owned(), uri.to_owned()));
                }
            }
            at = self.parent(element);
        }
        found
    }

    /// The namespace declarations of the element `key` itself, as written: those of its source
    /// tag, then its carried declarations.
    pub(super) fn declarations(&self, key: NodeKey) -> Vec<(&str, &str)> {
        let Some(view) = self.view(key) else {
            return Vec::new();
        };
        let document = &view.source.document;
        let mut out: Vec<(&str, &str)> = source_attributes(&view)
            .iter()
            .filter_map(|attribute| {
                let attribute = attribute.view(&document.strings);
                declared_prefix(&attribute.name).map(|prefix| (prefix, attribute.value))
            })
            .collect();
        if let Some(edit) = view.element_edit() {
            out.extend(
                edit.declarations
                    .iter()
                    .map(|(prefix, uri)| (prefix.as_str(), uri.as_str())),
            );
        }
        out
    }

    /// The URI that `prefix` binds at the element `key` in the current version, as written;
    /// `None` when no declaration binds it, or the nearest declares it empty.
    pub(super) fn binding(&self, key: NodeKey, prefix: &str) -> Option<&str> {
        if prefix == "xml" {
            return Some(XML_NAMESPACE);
        }
        let mut at = Some(key);
        while let Some(element) = at {
            if let Some((_, uri)) = self
                .declarations(element)
                .into_iter()
                .find(|(declared, _)| *declared == prefix)
            {
                return (!uri.is_empty()).then_some(uri);
            }
            at = self.parent(element);
        }
        None
    }

    /// The namespace that the prefix `prefix` (`""` for the default namespace) binds at the
    /// element `key` in the current version, after the aliases of the part, as
    /// [`Document::prefix_namespace`](crate::Document::prefix_namespace) reads it in a part as
    /// read; the prefix `xml` binds the XML namespace. `None` for a prefix that no declaration in
    /// scope binds, for one that the nearest declaration declares empty, and for a node that is
    /// no element. A format crate reads a prefix in an attribute's value through it, such as the
    /// namespaces that a choice of alternate content requires.
    #[must_use]
    pub fn prefix_namespace(&self, key: NodeKey, prefix: &str) -> Option<&str> {
        self.name(key)?;
        self.binding(key, prefix).map(|uri| self.shared.alias(uri))
    }

    /// A prefix other than the default that binds `namespace` at the element `key`, after the
    /// aliases of the part: `xml` for the XML namespace.
    pub(super) fn prefix_for(&self, key: NodeKey, namespace: &str) -> Option<String> {
        // The prefix `xml` binds the XML namespace everywhere, without a declaration
        // (Namespaces in XML 1.0, 3).
        if namespace == XML_NAMESPACE {
            return Some("xml".to_owned());
        }
        let mut seen: Vec<&str> = Vec::new();
        let mut at = Some(key);
        while let Some(element) = at {
            for (prefix, uri) in self.declarations(element) {
                if seen.contains(&prefix) {
                    continue;
                }
                seen.push(prefix);
                if !prefix.is_empty() && self.shared.alias(uri) == namespace {
                    return Some(prefix.to_owned());
                }
            }
            at = self.parent(element);
        }
        None
    }

    /// The prefixes that the subtree of `key` uses and does not declare itself: those of its
    /// elements' names (`""` for a name without a prefix), of their attributes, and in the
    /// values of the attributes of markup compatibility that name prefixes. `xml` needs no
    /// declaration.
    pub(super) fn free_prefixes(&self, key: NodeKey) -> Vec<String> {
        let mut found = Vec::new();
        self.collect_free(key, &mut Vec::new(), &mut found);
        found
    }

    fn collect_free(&self, key: NodeKey, declared: &mut Vec<String>, found: &mut Vec<String>) {
        let Some(name) = self.name(key) else {
            return;
        };
        let mark = declared.len();
        declared.extend(
            self.declarations(key)
                .into_iter()
                .map(|(prefix, _)| prefix.to_owned()),
        );
        let mut uses = vec![name.prefix.unwrap_or_default()];
        for attribute in self.attributes(key) {
            uses.extend(attribute_prefixes(&attribute, &name));
        }
        for prefix in uses {
            if prefix != "xml"
                && !declared.iter().any(|known| known == prefix)
                && !found.iter().any(|known| known == prefix)
            {
                found.push(prefix.to_owned());
            }
        }
        for child in self.children(key) {
            self.collect_free(child, declared, found);
        }
        declared.truncate(mark);
    }
}

/// The prefixes that `attribute` of the element `element` uses: its own, and those that its
/// value names when it is an attribute of markup compatibility that names prefixes.
fn attribute_prefixes<'a>(
    attribute: &ResolvedAttribute<'a>,
    element: &ResolvedName<'_>,
) -> Vec<&'a str> {
    let mut out: Vec<&'a str> = attribute.name.prefix.into_iter().collect();
    let name = &attribute.name;
    let lists = (name.namespace == Some(MARKUP_COMPATIBILITY)
        && PREFIX_LISTS.contains(&name.local))
        || (name.namespace.is_none()
            && name.local == "Requires"
            && element.namespace == Some(MARKUP_COMPATIBILITY)
            && element.local == "Choice");
    if lists {
        out.extend(
            attribute
                .value
                .split_ascii_whitespace()
                .map(|token| token.split_once(':').map_or(token, |(prefix, _)| prefix)),
        );
    }
    out
}

impl super::Shared {
    /// `uri` after the aliases of the part.
    pub(super) fn alias<'u>(&'u self, uri: &'u str) -> &'u str {
        self.aliases
            .iter()
            .find(|(from, _)| from == uri)
            .map_or(uri, |(_, to)| to.as_str())
    }
}
