//! The splices of a change of one node of a part: an element added next to or inside an
//! element, an element replaced or removed, an attribute added, replaced or removed, and the
//! text of an element replaced or removed.

use f_office_xml::{
    AttributeSpan, Document, Equality, Limits as XmlLimits, NodeId, NodeKind, escaped,
};

use super::build::{fragment, wrap_empty};
use super::path::{QualifiedName, Selected};
use super::text::check_characters;
use super::tree::Tree;
use super::{NodeShape, PatchFault, Position, ShapeFault, Side, Splice};
use crate::transaction::lower::tags::end_tag_start;

/// The splices of the change `change`, of the operation `edit`, of the node `selected` of
/// `tree`.
pub(super) fn splices(
    tree: &Tree<'_>,
    edit: usize,
    selected: &Selected,
    change: &NodeShape<'_>,
    limits: &XmlLimits,
) -> Result<Vec<Splice>, PatchFault> {
    match selected {
        Selected::Element { node, parent } => element(tree, edit, (*node, *parent), change, limits),
        Selected::Attribute {
            node,
            name,
            namespace,
        } => attribute(tree, edit, *node, (name, namespace.as_deref()), change),
        Selected::Text { node } => text(tree, edit, *node, change),
    }
}

/// The splices of a change of the element `node`, whose parent element is `parent`, none for
/// the root element: the root element takes only an addition inside it, so that the part keeps
/// one root element.
fn element(
    tree: &Tree<'_>,
    edit: usize,
    (node, parent): (NodeId, Option<NodeId>),
    change: &NodeShape<'_>,
    limits: &XmlLimits,
) -> Result<Vec<Splice>, PatchFault> {
    let doc = tree.doc;
    let span = tree.checked_span(node)?;
    let parent = || parent.ok_or(PatchFault::RootElement);
    match change {
        NodeShape::Add { pos, value } => {
            let pos = pos.ok_or(PatchFault::Shape(ShapeFault::NoPos))?;
            let scope = match pos {
                Position::Before | Position::After => parent()?,
                Position::Prepend | Position::Append => node,
            };
            parses_at(doc, scope, value, limits)?;
            let splice = match pos {
                Position::Before => sided(edit, span.start, value, Side::Before),
                Position::After => sided(edit, span.end, value, Side::After),
                Position::Prepend | Position::Append => {
                    match wrap_empty(tree.bytes, &span, value) {
                        Some(wrapped) => Splice::new(edit, span, wrapped),
                        // A prepend stays after the start tag and an append before the end tag, so
                        // that they come first and last among the additions at their place: new
                        // properties stay before the marks of a comment.
                        None if pos == Position::Prepend => {
                            sided(edit, tree.start_tag(node)?.end, value, Side::After)
                        }
                        None => sided(edit, end_tag_start(tree.bytes, &span), value, Side::Before),
                    }
                }
            };
            Ok(vec![splice])
        }
        NodeShape::Replace { value, expect } => {
            let parent = parent()?;
            expect_element(doc, node, *expect, limits)?;
            let parsed = parses_at(doc, parent, value, limits)?;
            if parsed == 0 {
                return Err(PatchFault::EmptyValue);
            }
            Ok(vec![Splice::new(edit, span, (*value).to_owned())])
        }
        NodeShape::Remove { expect } => {
            parent()?;
            expect_element(doc, node, *expect, limits)?;
            Ok(vec![Splice::new(edit, span, String::new())])
        }
    }
}

/// An addition of `xml` at `point`, on the side `side`.
fn sided(edit: usize, point: usize, xml: &str, side: Side) -> Splice {
    Splice {
        edit,
        range: point..point,
        xml: xml.to_owned(),
        side,
    }
}

/// Checks that `xml` parses as content of the element `scope`, with the namespace declarations
/// in scope there, and gives the number of its nodes besides white space.
fn parses_at(
    doc: &Document,
    scope: NodeId,
    xml: &str,
    limits: &XmlLimits,
) -> Result<usize, PatchFault> {
    let fragment =
        fragment(xml, &doc.namespaces_in_scope(scope), limits).map_err(PatchFault::XmlNotValid)?;
    let parsed = fragment.document();
    Ok(fragment
        .nodes()
        .iter()
        .filter(|&&node| !matches!(parsed.kind(node), Some(NodeKind::Text(text)) if text.trim().is_empty()))
        .count())
}

/// Checks that the element `node` equals `expect` by namespace: the same names by their
/// namespace URI, the same attributes in any order and the same text, exactly.
pub(super) fn check_expect_element(
    doc: &Document,
    node: NodeId,
    expect: Option<&str>,
    limits: &XmlLimits,
) -> Result<(), PatchFault> {
    expect_element(doc, node, expect, limits)
}

/// Checks that the element `node` equals `expect` by namespace: the same names by their
/// namespace URI, the same attributes in any order and the same text, exactly.
fn expect_element(
    doc: &Document,
    node: NodeId,
    expect: Option<&str>,
    limits: &XmlLimits,
) -> Result<(), PatchFault> {
    let expect = expect.ok_or(PatchFault::Shape(ShapeFault::NoExpect))?;
    let expected = fragment(expect, &doc.namespaces_in_scope(node), limits)
        .map_err(PatchFault::ExpectNotXml)?;
    let found = expected.document();
    let nodes: Vec<NodeId> = expected
        .nodes()
        .iter()
        .copied()
        .filter(|&child| !matches!(found.kind(child), Some(NodeKind::Text(text)) if text.trim().is_empty()))
        .collect();
    let [one] = nodes.as_slice() else {
        return Err(PatchFault::ExpectNotOneElement);
    };
    if found.element(*one).is_none() {
        return Err(PatchFault::ExpectNotOneElement);
    }
    if doc.same_tree(node, (found, *one), Equality::ByNamespace) {
        Ok(())
    } else {
        Err(PatchFault::ExpectDiffers)
    }
}

/// Where the attribute `name` of the namespace `namespace` of the element `node` stands in the
/// part, as the part writes it; a namespace declaration is no such attribute.
fn written(
    tree: &Tree<'_>,
    node: NodeId,
    (name, namespace): (&QualifiedName, Option<&str>),
) -> Result<AttributeSpan, PatchFault> {
    let doc = tree.doc;
    let element = doc.element(node).ok_or(PatchFault::NoAttribute)?;
    let index = (element.attributes.into_iter())
        .position(|attribute| {
            let declaration = matches!(
                (attribute.name.prefix, attribute.name.local),
                (Some("xmlns"), _) | (None, "xmlns")
            );
            !declaration
                && attribute.name.local == name.local
                && attribute.name.namespace.map(|ns| doc.namespace_uri(ns)) == namespace
        })
        .ok_or(PatchFault::NoAttribute)?;
    doc.attribute_span(node, index)
        .map_err(|_| PatchFault::NoAttribute)
}

/// The splices of a change of the attribute `name`, of the namespace `namespace`, of the
/// element `node`.
fn attribute(
    tree: &Tree<'_>,
    edit: usize,
    node: NodeId,
    (name, namespace): (&QualifiedName, Option<&str>),
    change: &NodeShape<'_>,
) -> Result<Vec<Splice>, PatchFault> {
    let doc = tree.doc;
    let span = tree.checked_span(node)?;
    let current = doc.attribute(node, namespace, &name.local);
    match change {
        NodeShape::Add { pos, value } => {
            if pos.is_some() {
                return Err(PatchFault::Shape(ShapeFault::PosNotTaken));
            }
            if current.is_some() {
                return Err(PatchFault::AttributeExists);
            }
            if let Some(prefix) = &name.prefix
                && doc.prefix_namespace(node, prefix) != namespace
            {
                return Err(PatchFault::AttributePrefix(prefix.clone()));
            }
            check_characters(value, false)?;
            // An empty-element tag ends in `/>`, a start tag in `>`.
            let tag = tree.start_tag(node)?;
            let close = if tag.end == span.end { 2 } else { 1 };
            let point = tag.end.saturating_sub(close);
            Ok(vec![Splice::new(
                edit,
                point..point,
                format!(r#" {name}="{}""#, escaped(value)),
            )])
        }
        NodeShape::Replace { value, expect } => {
            let current = current.ok_or(PatchFault::NoAttribute)?;
            if expect.is_some_and(|expect| expect != current) {
                return Err(PatchFault::ExpectDiffers);
            }
            check_characters(value, false)?;
            let written = written(tree, node, (name, namespace))?;
            // The value may stand in either quotation mark.
            let value = escaped(value).replace('\'', "&apos;");
            Ok(vec![Splice::new(edit, written.value, value)])
        }
        NodeShape::Remove { expect } => {
            let current = current.ok_or(PatchFault::NoAttribute)?;
            if expect.is_some_and(|expect| expect != current) {
                return Err(PatchFault::ExpectDiffers);
            }
            let written = written(tree, node, (name, namespace))?;
            Ok(vec![Splice::new(edit, written.whole, String::new())])
        }
    }
}

/// The splices of a change of the text of the element `node`, which holds no element.
fn text(
    tree: &Tree<'_>,
    edit: usize,
    node: NodeId,
    change: &NodeShape<'_>,
) -> Result<Vec<Splice>, PatchFault> {
    let doc = tree.doc;
    if doc.child_elements(node).next().is_some() {
        return Err(PatchFault::NotTextOnly);
    }
    let span = tree.checked_span(node)?;
    let current = doc.text_content(node);
    let (value, expect) = match change {
        NodeShape::Add { .. } => return Err(PatchFault::Shape(ShapeFault::AddToText)),
        NodeShape::Replace { value, expect } => (*value, *expect),
        NodeShape::Remove { expect } => ("", *expect),
    };
    if expect.is_some_and(|expect| expect != current) {
        return Err(PatchFault::ExpectDiffers);
    }
    check_characters(value, true)?;
    let content = escaped(value);
    if let Some(wrapped) = wrap_empty(tree.bytes, &span, &content) {
        return Ok(if value.is_empty() {
            Vec::new()
        } else {
            vec![Splice::new(edit, span, wrapped)]
        });
    }
    let open = tree.start_tag(node)?.end;
    let close = end_tag_start(tree.bytes, &span);
    Ok(vec![Splice::new(edit, open..close, content)])
}
