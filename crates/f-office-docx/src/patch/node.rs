//! The rewrites of a change of one node of a part: an element added next to or inside an
//! element, an element replaced or removed, an attribute added, replaced or removed, and the
//! text of an element replaced or removed.

use f_office_xml::{
    AttributeSpan, Document, Equality, Limits as XmlLimits, NodeId, NodeKey, NodeKind, escaped,
};

use super::build::fragment;
use super::path::{QualifiedName, Selected};
use super::text::check_characters;
use super::tree::Tree;
use super::{NodeShape, PatchFault, Position, ShapeFault};
use crate::transaction::lower::rewrite::{AttributeName, Place, Rewrite, Side, written_attribute};

/// The rewrites of the change `change`, of the operation `edit`, of the node `selected` of
/// `tree`.
pub(super) fn rewrites(
    tree: &Tree<'_>,
    edit: usize,
    selected: &Selected,
    change: &NodeShape<'_>,
    limits: &XmlLimits,
) -> Result<Vec<Rewrite>, PatchFault> {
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

/// The rewrites of a change of the element `node`, whose parent element is `parent`, none for
/// the root element: the root element takes only an addition inside it, so that the part keeps
/// one root element.
fn element(
    tree: &Tree<'_>,
    edit: usize,
    (node, parent): (NodeId, Option<NodeId>),
    change: &NodeShape<'_>,
    limits: &XmlLimits,
) -> Result<Vec<Rewrite>, PatchFault> {
    let doc = tree.doc;
    tree.checked_span(node)?;
    let key = tree.key(node);
    let parent = || parent.ok_or(PatchFault::RootElement);
    match change {
        NodeShape::Add { pos, value } => {
            let pos = pos.ok_or(PatchFault::Shape(ShapeFault::NoPos))?;
            let scope = match pos {
                Position::Before | Position::After => parent()?,
                Position::Prepend | Position::Append => node,
            };
            parses_at(doc, scope, value, limits)?;
            let (place, side) = added_at(key, pos);
            Ok(vec![
                Rewrite::new(edit, place, (*value).to_owned()).on(side),
            ])
        }
        NodeShape::Replace { value, expect } => {
            let parent = parent()?;
            expect_element(doc, node, *expect, limits)?;
            let parsed = parses_at(doc, parent, value, limits)?;
            if parsed == 0 {
                return Err(PatchFault::EmptyValue);
            }
            Ok(vec![Rewrite::node(edit, key, (*value).to_owned())])
        }
        NodeShape::Remove { expect } => {
            parent()?;
            expect_element(doc, node, *expect, limits)?;
            Ok(vec![Rewrite::node(edit, key, String::new())])
        }
    }
}

/// The place and the side of an addition at `pos` of the element `key`. A prepend stays after
/// the start tag and an append before the end tag, so that they come first and last among the
/// additions at their place: new properties stay before the marks of a comment.
pub(super) const fn added_at(key: NodeKey, pos: Position) -> (Place, Side) {
    match pos {
        Position::Before => (Place::Before(key), Side::Before),
        Position::After => (Place::After(key), Side::After),
        Position::Prepend => (Place::First(key), Side::After),
        Position::Append => (Place::Last(key), Side::Before),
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

/// Where the attribute `name` of the element `node` stands in the part, as the part writes it;
/// a namespace declaration is no such attribute.
fn written(
    tree: &Tree<'_>,
    node: NodeId,
    name: &AttributeName,
) -> Result<AttributeSpan, PatchFault> {
    written_attribute(tree.part, node, name).ok_or(PatchFault::NoAttribute)
}

/// The rewrites of a change of the attribute `name`, of the namespace `namespace`, of the
/// element `node`.
fn attribute(
    tree: &Tree<'_>,
    edit: usize,
    node: NodeId,
    (name, namespace): (&QualifiedName, Option<&str>),
    change: &NodeShape<'_>,
) -> Result<Vec<Rewrite>, PatchFault> {
    let doc = tree.doc;
    tree.checked_span(node)?;
    let key = tree.key(node);
    let current = doc.attribute(node, namespace, &name.local);
    let named = AttributeName {
        namespace: namespace.map(str::to_owned),
        local: name.local.clone(),
        written: name.to_string(),
    };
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
            tree.start_tag(node)?;
            Ok(vec![Rewrite::new(
                edit,
                Place::Attribute(key, named),
                (*value).to_owned(),
            )])
        }
        NodeShape::Replace { value, expect } => {
            let current = current.ok_or(PatchFault::NoAttribute)?;
            if expect.is_some_and(|expect| expect != current) {
                return Err(PatchFault::ExpectDiffers);
            }
            check_characters(value, false)?;
            written(tree, node, &named)?;
            Ok(vec![Rewrite::new(
                edit,
                Place::Attribute(key, named),
                (*value).to_owned(),
            )])
        }
        NodeShape::Remove { expect } => {
            let current = current.ok_or(PatchFault::NoAttribute)?;
            if expect.is_some_and(|expect| expect != current) {
                return Err(PatchFault::ExpectDiffers);
            }
            written(tree, node, &named)?;
            Ok(vec![Rewrite::new(
                edit,
                Place::NoAttribute(key, named),
                String::new(),
            )])
        }
    }
}

/// The rewrites of a change of the text of the element `node`, which holds no element.
fn text(
    tree: &Tree<'_>,
    edit: usize,
    node: NodeId,
    change: &NodeShape<'_>,
) -> Result<Vec<Rewrite>, PatchFault> {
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
    // An element written as one empty tag that stays empty stays as written.
    if value.is_empty() && tree.start_tag(node)?.end == span.end {
        return Ok(Vec::new());
    }
    Ok(vec![Rewrite::new(
        edit,
        Place::Content(tree.key(node)),
        escaped(value),
    )])
}
