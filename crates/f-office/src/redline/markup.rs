//! Markup helpers of the redline's passes: the markup of a part's elements, the qualified
//! names of new WordprocessingML markup, and the attributes of an element or an XML fragment
//! with the places of their values, by which an element's markup is written again.

use std::ops::Range;

use f_office_xml::{Document as XmlDoc, NodeId, escaped, qualified};

use super::W_NS;

/// The markup of `node` as the part writes it.
pub(super) fn slice(doc: &XmlDoc, xml: &str, node: NodeId) -> Option<String> {
    xml.get(doc.span(node).ok()?).map(str::to_owned)
}

/// The markup between the start and end tags of `node`: from its first child element to its
/// last.
pub(super) fn inner(doc: &XmlDoc, xml: &str, node: NodeId) -> Option<String> {
    let mut children = doc.child_elements(node);
    let first = children.next()?;
    let last = children.last().unwrap_or(first);
    let start = doc.span(first).ok()?.start;
    let end = doc.span(last).ok()?.end;
    xml.get(start..end).map(str::to_owned)
}

/// The start tag of `node` as the part `xml` writes it; none for an empty-element tag, which
/// has no end tag.
pub(super) fn start_tag(doc: &XmlDoc, xml: &str, node: NodeId) -> Option<String> {
    let tag = doc.start_tag_span(node).ok()?;
    if tag.end == doc.span(node).ok()?.end {
        return None;
    }
    xml.get(tag).map(str::to_owned)
}

/// The part `xml`, read as `doc`, cut where a new last child of the element `node` goes: after
/// its last child element, else after its start tag; an empty-element tag is written as a start
/// tag and an end tag around the cut.
pub(super) fn split_after_children(
    doc: &XmlDoc,
    xml: &str,
    node: NodeId,
) -> Option<(String, String)> {
    let span = doc.span(node).ok()?;
    let tag = doc.start_tag_span(node).ok()?;
    if tag.end == span.end {
        let open = xml.get(span.start..tag.end)?.strip_suffix("/>")?.trim_end();
        let name = doc.element(node)?.name;
        let qualified = qualified(name.prefix, name.local);
        return Some((
            format!("{}{open}>", xml.get(..span.start)?),
            format!("</{qualified}>{}", xml.get(span.end..)?),
        ));
    }
    let at = match doc.child_elements(node).last() {
        Some(last) => doc.span(last).ok()?.end,
        None => tag.end,
    };
    Some((xml.get(..at)?.to_owned(), xml.get(at..)?.to_owned()))
}

/// The part `xml`, read as `doc`, with the markup that `children` writes for the prefix of its
/// root element (none for a root in the default namespace) as the root's last children.
pub(super) fn with_last_children(
    doc: &XmlDoc,
    xml: &str,
    children: impl FnOnce(Option<&str>) -> String,
) -> Option<String> {
    let root = doc.root().ok()?;
    let children = children(doc.element(root)?.name.prefix);
    let (before, after) = split_after_children(doc, xml, root)?;
    Some(format!("{before}{children}{after}"))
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

/// One attribute of an element: the element's namespace and local name, the attribute's
/// namespace, local name, value, and the place of its value between its quotes in the parsed bytes.
pub(super) struct PlacedAttribute {
    pub(super) element_namespace: Option<String>,
    pub(super) element_local: String,
    pub(super) namespace: Option<String>,
    pub(super) local: String,
    pub(super) value: String,
    pub(super) place: Range<usize>,
}

/// The attributes of the element `node` and of the elements inside it, in document order,
/// namespace declarations included.
pub(super) fn placed_attributes(doc: &XmlDoc, node: NodeId) -> Vec<PlacedAttribute> {
    let mut found = Vec::new();
    let mut stack = vec![node];
    while let Some(next) = stack.pop() {
        if let Some(element) = doc.element(next) {
            let el_ns = element
                .name
                .namespace
                .map(|ns| doc.namespace_uri(ns).to_owned());
            let el_local = element.name.local;
            for (index, attribute) in element.attributes.into_iter().enumerate() {
                if let Ok(span) = doc.attribute_span(next, index) {
                    found.push(PlacedAttribute {
                        element_namespace: el_ns.clone(),
                        element_local: el_local.to_owned(),
                        namespace: (attribute.name.namespace)
                            .map(|ns| doc.namespace_uri(ns).to_owned()),
                        local: attribute.name.local.to_owned(),
                        value: attribute.value.to_owned(),
                        place: span.value,
                    });
                }
            }
        }
        let children: Vec<NodeId> = doc.child_elements(next).collect();
        stack.extend(children.into_iter().rev());
    }
    found
}

/// The attributes of the elements of the XML fragment `xml`, read with the declarations
/// `namespaces` in scope within `limits`, each value's place counted from the start of `xml`;
/// none when the fragment does not read.
pub(super) fn fragment_attributes(
    xml: &str,
    namespaces: &[(String, String)],
    limits: &f_office_xml::Limits,
) -> Vec<PlacedAttribute> {
    let Ok(fragment) = XmlDoc::parse_fragment(xml.as_bytes(), namespaces, limits) else {
        return Vec::new();
    };
    (fragment.nodes().iter())
        .flat_map(|&node| placed_attributes(fragment.document(), node))
        .collect()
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
            .filter_map(
                |attribute| match (attribute.name.prefix, attribute.name.local) {
                    (Some("xmlns"), prefix) => Some(prefix),
                    (None, "xmlns") => Some(""),
                    _ => None,
                },
            )
            .collect()
    });
    (doc.namespaces_in_scope(node).into_iter())
        .filter(|(prefix, _)| !own.contains(&prefix.as_str()))
        .filter(|declaration| !in_scope.contains(declaration))
        .collect()
}

/// `xml` with the attribute value at each place of `values`, counted from the start of `xml`,
/// replaced by its new value.
pub(super) fn with_values(xml: &str, values: &[(Range<usize>, String)]) -> Option<String> {
    let edits = (values.iter())
        .map(|(place, value)| (place.clone(), quoted(value)))
        .collect();
    spliced(xml, 0, edits)
}

/// The markup of the element `node`, `markup` as the part writes it, with the attribute value
/// at each place of `values` ([`placed_attributes`]) replaced by its new value and a
/// declaration of each namespace of `declarations` at the end of its start tag.
pub(super) fn rewritten(
    doc: &XmlDoc,
    node: NodeId,
    markup: &str,
    values: &[(Range<usize>, String)],
    declarations: &[(String, String)],
) -> Option<String> {
    let span = doc.span(node).ok()?;
    let tag = doc.start_tag_span(node).ok()?;
    // An empty-element tag ends in `/>`, a start tag in `>`.
    let close = if tag.end == span.end { 2 } else { 1 };
    let at = tag.end.checked_sub(close)?;
    let mut edits: Vec<(Range<usize>, String)> = (values.iter())
        .map(|(place, value)| (place.clone(), quoted(value)))
        .collect();
    edits.push((at..at, declarations.iter().map(declaration).collect()));
    spliced(markup, span.start, edits)
}

/// `value` written for an attribute value in either quotation mark.
fn quoted(value: &str) -> String {
    escaped(value).replace('\'', "&apos;")
}

/// The declaration of the namespace `uri` with the prefix `prefix` (`""` for the default
/// namespace), as an attribute after a space.
fn declaration((prefix, uri): &(String, String)) -> String {
    let colon = if prefix.is_empty() { "" } else { ":" };
    format!(r#" xmlns{colon}{prefix}="{}""#, escaped(uri))
}

/// `text`, which starts at the offset `offset` of its part, with each range of `edits`, counted
/// in the part and apart from each other, replaced by its markup; none when a range is not in
/// `text`.
fn spliced(text: &str, offset: usize, mut edits: Vec<(Range<usize>, String)>) -> Option<String> {
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (range, markup) in edits {
        let start = range.start.checked_sub(offset)?;
        let end = range.end.checked_sub(offset)?;
        out.push_str(text.get(at..start)?);
        out.push_str(&markup);
        at = end;
    }
    out.push_str(text.get(at..)?);
    Some(out)
}

#[cfg(test)]
mod tests;
