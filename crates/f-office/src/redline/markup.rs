//! Markup helpers of the redline's passes: the markup and places of the nodes of an editable XML
//! part, the qualified names of new WordprocessingML markup, the attributes of an element or of
//! an operation's XML payload, whose values the passes set, and the declarations that a copied
//! element carries.

use std::fmt::Write as _;
use std::ops::Range;
use std::sync::Arc;

use f_office_xml::{
    Document as XmlDoc, Error as XmlError, Limits, NodeId, NodeKey, XmlPart, escaped,
};

use super::W_NS;

/// The markup of the node `node` of the part as read, as the current version of `part` writes
/// it.
pub(super) fn slice(part: &XmlPart, node: NodeId) -> Option<String> {
    String::from_utf8(part.node_bytes(part.key(node))).ok()
}

/// The start tag of the element `node` as the part as read writes it; none for an
/// empty-element tag, which has no end tag.
pub(super) fn start_tag(part: &XmlPart, node: NodeId) -> Option<String> {
    let doc = part.original();
    let tag = doc.start_tag_span(node).ok()?;
    if tag.end == doc.span(node).ok()?.end {
        return None;
    }
    let bytes = part.original_bytes().get(tag)?;
    std::str::from_utf8(bytes).ok().map(str::to_owned)
}

/// The element that holds the node `node` in the current version of `part`, and the place of
/// the node among its children.
///
/// # Errors
///
/// Returns [`XmlError::NoSuchNode`] for a node that no element of the current version holds.
pub(super) fn place(part: &XmlPart, node: NodeKey) -> Result<(NodeKey, usize), XmlError> {
    let parent = part.parent(node).ok_or(XmlError::NoSuchNode)?;
    let index = (part.children(parent))
        .position(|child| child == node)
        .ok_or(XmlError::NoSuchNode)?;
    Ok((parent, index))
}

/// Puts the nodes of `xml` in place of the node `node` of `part`: a removal for empty XML.
///
/// # Errors
///
/// Returns [`XmlError`] when no element holds the node, or when `xml` does not read in its
/// place ([`XmlPart::replace_children`]).
pub(super) fn replace_node(part: &mut XmlPart, node: NodeKey, xml: &str) -> Result<(), XmlError> {
    let (parent, index) = place(part, node)?;
    part.replace_children(parent, index..index + 1, xml)
        .map(drop)
}

/// The places among the children of the element `node` of `part` from its first child element
/// to its last one; an empty range at the start for an element without child elements.
pub(super) fn element_range(part: &XmlPart, node: NodeKey) -> Range<usize> {
    let mut elements = (part.children(node).enumerate())
        .filter(|&(_, child)| part.name(child).is_some())
        .map(|(index, _)| index);
    match elements.next() {
        Some(first) => first..elements.last().unwrap_or(first) + 1,
        None => 0..0,
    }
}

/// Puts the markup that `children` writes for the prefix of the root element of `part` (none
/// for a root in the default namespace) among the root's children: after its last child
/// element, else first.
///
/// # Errors
///
/// Returns [`XmlError`] when the part has no root element, or when the markup does not read
/// there ([`XmlPart::replace_children`]).
pub(super) fn with_last_children(
    part: &mut XmlPart,
    children: impl FnOnce(Option<&str>) -> String,
) -> Result<(), XmlError> {
    let root = part.root_element()?;
    let children = children(part.name(root).and_then(|name| name.prefix));
    let at = element_range(part, root).end;
    part.replace_children(root, at..at, &children).map(drop)
}

/// The qualified names of new WordprocessingML markup next to an element of a part: the
/// prefix of that element's own name, and a declaration of the namespace for the attributes
/// when that prefix is the default namespace's.
pub(super) struct Names {
    pub(super) prefix: String,
    pub(super) attribute: String,
    pub(super) declaration: String,
}

impl Names {
    /// The names of new markup next to the WordprocessingML element `node`.
    pub(super) fn of(doc: &XmlDoc, node: NodeId) -> Self {
        match doc.element(node).and_then(|element| element.name.prefix) {
            Some(prefix) => Self {
                prefix: format!("{prefix}:"),
                attribute: format!("{prefix}:"),
                declaration: String::new(),
            },
            None => Self {
                prefix: String::new(),
                attribute: "w:".to_owned(),
                declaration: format!(" xmlns:w=\"{W_NS}\""),
            },
        }
    }

    /// The empty element `local` whose `w:id` is `id`, such as a comment's range start.
    pub(super) fn with_id(&self, local: &str, id: &str) -> String {
        let Self {
            prefix,
            attribute,
            declaration,
        } = self;
        format!(
            "<{prefix}{local}{declaration} {attribute}id=\"{}\"/>",
            escaped(id)
        )
    }
}

/// One attribute of an element, other than a namespace declaration: the element, its namespace
/// and local name, and the attribute's namespace, local name and value.
pub(super) struct ElementAttribute {
    pub(super) element: NodeId,
    pub(super) element_namespace: Option<String>,
    pub(super) element_local: String,
    pub(super) namespace: Option<String>,
    pub(super) local: String,
    pub(super) value: String,
}

impl ElementAttribute {
    /// Sets this attribute, of the part as read, to `value` in the current version of `part`.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`XmlPart::set_attribute`].
    pub(super) fn set(&self, part: &mut XmlPart, value: &str) -> Result<(), XmlError> {
        part.set_attribute(
            part.key(self.element),
            self.namespace.as_deref(),
            &self.local,
            value,
        )
    }
}

/// The attributes of the element `node` and of the elements inside it, in document order,
/// without the namespace declarations.
pub(super) fn attributes(doc: &XmlDoc, node: NodeId) -> Vec<ElementAttribute> {
    let mut found = Vec::new();
    let mut stack = vec![node];
    while let Some(next) = stack.pop() {
        if let Some(element) = doc.element(next) {
            let element_namespace =
                (element.name.namespace).map(|namespace| doc.namespace_uri(namespace).to_owned());
            for attribute in element.attributes {
                if declared_prefix(attribute.name.prefix, attribute.name.local).is_some() {
                    continue;
                }
                found.push(ElementAttribute {
                    element: next,
                    element_namespace: element_namespace.clone(),
                    element_local: element.name.local.to_owned(),
                    namespace: (attribute.name.namespace)
                        .map(|namespace| doc.namespace_uri(namespace).to_owned()),
                    local: attribute.name.local.to_owned(),
                    value: attribute.value.to_owned(),
                });
            }
        }
        let children: Vec<NodeId> = doc.child_elements(next).collect();
        stack.extend(children.into_iter().rev());
    }
    found
}

/// The XML payload of an operation, such as an element copied from the revised document, read
/// as the content of an element at which the payload's namespaces are in scope, to set the
/// values of its attributes.
pub(super) struct PayloadXml {
    /// The payload as the content of a root element that declares the namespaces.
    part: XmlPart,
}

impl PayloadXml {
    /// The payload `xml`, read with the namespace declarations `namespaces` in scope within
    /// `limits`, each URI bound as written; none when it does not read, or names a prefix
    /// that neither it nor `namespaces` declares.
    pub(super) fn read(
        xml: &str,
        namespaces: &[(String, String)],
        limits: &Limits,
    ) -> Option<Self> {
        let mut declarations = String::new();
        for (prefix, uri) in namespaces {
            let colon = if prefix.is_empty() { "" } else { ":" };
            let quote = if uri.contains('"') { '\'' } else { '"' };
            let _ = write!(declarations, " xmlns{colon}{prefix}={quote}{uri}{quote}");
        }
        let held = format!("<payload{declarations}>{xml}</payload>");
        let part = XmlPart::parse(Arc::from(held.into_bytes()), limits, &[]).ok()?;
        part.original()
            .undeclared_prefixes()
            .is_empty()
            .then_some(Self { part })
    }

    /// The attributes of the payload's elements, in document order, without the namespace
    /// declarations.
    pub(super) fn attributes(&self) -> Vec<ElementAttribute> {
        let doc = self.part.original();
        doc.root().map_or_else(
            |_| Vec::new(),
            |root| {
                (doc.child_elements(root))
                    .flat_map(|node| attributes(doc, node))
                    .collect()
            },
        )
    }

    /// The payload with each attribute of `values`, one of [`Self::attributes`], set to its
    /// new value; every other byte as written.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`XmlPart::set_attribute`].
    pub(super) fn with_values(
        &self,
        values: &[(&ElementAttribute, String)],
    ) -> Result<String, XmlError> {
        let mut part = self.part.clone();
        for (attribute, value) in values {
            attribute.set(&mut part, value)?;
        }
        let root = part.root_element()?;
        let bytes: Vec<u8> = (part.children(root))
            .flat_map(|child| part.node_bytes(child))
            .collect();
        String::from_utf8(bytes).map_err(|error| XmlError::Syntax(error.to_string()))
    }
}

/// The namespaces in scope at the element `node` that it does not declare itself and that
/// `in_scope` does not declare with the same prefix and URI.
pub(super) fn undeclared(
    doc: &XmlDoc,
    node: NodeId,
    in_scope: &[(String, String)],
) -> Vec<(String, String)> {
    let own: Vec<&str> = doc.element(node).map_or_else(Vec::new, |element| {
        (element.attributes.into_iter())
            .filter_map(|attribute| declared_prefix(attribute.name.prefix, attribute.name.local))
            .collect()
    });
    (doc.namespaces_in_scope(node).into_iter())
        .filter(|(prefix, _)| !own.contains(&prefix.as_str()))
        .filter(|declaration| !in_scope.contains(declaration))
        .collect()
}

/// The prefix that an attribute of the prefix `prefix` and local name `local` declares (`""`
/// for the default namespace); none for an attribute that declares no namespace.
fn declared_prefix<'a>(prefix: Option<&str>, local: &'a str) -> Option<&'a str> {
    match (prefix, local) {
        (Some("xmlns"), prefix) => Some(prefix),
        (None, "xmlns") => Some(""),
        _ => None,
    }
}

/// `markup`, the markup of one element that reads with the namespace declarations `scope` in
/// scope within `limits`, with a declaration of each namespace of `declarations` at the end of
/// its start tag; `markup` as it is when there is none to add, and none when it does not read
/// as one element.
pub(super) fn with_declarations(
    markup: String,
    scope: &[(String, String)],
    declarations: &[(String, String)],
    limits: &Limits,
) -> Option<String> {
    if declarations.is_empty() {
        return Some(markup);
    }
    let fragment = XmlDoc::parse_fragment(markup.as_bytes(), scope, limits).ok()?;
    let doc = fragment.document();
    let &[element] = fragment.nodes() else {
        return None;
    };
    let span = doc.span(element).ok()?;
    let tag = doc.start_tag_span(element).ok()?;
    // An empty-element tag ends in `/>`, a start tag in `>`.
    let close = if tag.end == span.end { 2 } else { 1 };
    let at = tag.end.checked_sub(close)?;
    let added: String = declarations.iter().map(declaration).collect();
    Some(format!("{}{added}{}", markup.get(..at)?, markup.get(at..)?))
}

/// The declaration of the namespace `uri` with the prefix `prefix` (`""` for the default
/// namespace), as an attribute after a space.
fn declaration((prefix, uri): &(String, String)) -> String {
    let colon = if prefix.is_empty() { "" } else { ":" };
    format!(r#" xmlns{colon}{prefix}="{}""#, escaped(uri))
}

#[cfg(test)]
mod tests;
