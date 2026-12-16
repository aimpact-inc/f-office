//! The tracked changes of the operations of a list: the operations on ranges of a paragraph's
//! text, and on elements, which add or remove paragraphs, rows and tables as tracked insertions
//! and deletions and record the properties before a change of a paragraph's or a run's
//! properties (`w:pPrChange`, `w:rPrChange`). The markup comes from the shared lowering of
//! tracked changes; this module finds what each operation changes in the part as read.

use std::ops::Range;

use f_office_xml::{Limits as XmlLimits, NodeId, NodeKind};

use super::build::{self, check_fragment, prefix, wrap_empty};
use super::node;
use super::path::Selected;
use super::text::{TextCut, place_cuts, walk};
use super::tree::Tree;
use super::{NodeShape, PatchError, PatchFault, Position, ShapeFault, TrackChanges};
use crate::ns::W;
use crate::source_tree::Written;
use crate::transaction::lower::revisions::text::tracked_text;
use crate::transaction::lower::revisions::{
    mark_deleted_paragraph, mark_inserted_paragraph, mark_tracked_row, mark_tracked_table,
    original_props, track_attrs, wrap_inserted_children,
};
use crate::transaction::lower::rewrite::Rewrite;
use crate::transaction::lower::tags::end_tag_start;

/// Plans tracked-change rewrites for text-range operations `cuts` in `paragraph`.
pub(super) fn tracked_text_rewrites(
    main: &Tree<'_>,
    paragraph: NodeId,
    cuts: &[TextCut<'_>],
    track: &TrackChanges,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
) -> Result<Vec<Rewrite>, PatchError> {
    let doc = main.doc;
    let walk = walk(main, paragraph);
    let placed = place_cuts(&walk, doc, cuts)?;
    let first_edit = cuts.first().map_or(0, |cut| cut.edit);
    let w = prefix(doc, paragraph).map_err(super::at_edit(first_edit))?;
    let tree = Written {
        doc,
        bytes: main.bytes,
    };
    let mut check = |node, xml: &str| check_fragment(main, node, xml);
    let units = tracked_text(
        &tree,
        &w,
        (&walk, &placed),
        track.stamp(),
        next_id,
        &mut check,
    )
    .map_err(|fault| PatchError {
        edit: Some(fault.edit),
        fault: fault.fault,
    })?;
    Ok(units
        .into_iter()
        .map(|unit| Rewrite::node(unit.edit, main.key(unit.node), unit.xml))
        .collect())
}

struct NodeTrackCtx<'a> {
    tree: &'a Tree<'a>,
    edit: usize,
    selected: &'a Selected,
    target: NodeId,
    parent: Option<NodeId>,
    track: &'a TrackChanges,
    limits: &'a XmlLimits,
}

/// Plans tracked-change rewrites for a node operation (`Add`, `Replace`, `Remove`) on a
/// WordprocessingML element, delegating non-tracked targets (attributes, text nodes, styles,
/// etc.) to [`node::rewrites`].
pub(super) fn tracked_node_rewrites(
    tree: &Tree<'_>,
    edit: usize,
    selected: &Selected,
    change: &NodeShape<'_>,
    track: &TrackChanges,
    limits: &XmlLimits,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
) -> Result<Vec<Rewrite>, PatchFault> {
    let Selected::Element {
        node: target,
        parent,
    } = selected
    else {
        return node::rewrites(tree, edit, selected, change, limits);
    };
    let doc = tree.doc;
    let ctx = NodeTrackCtx {
        tree,
        edit,
        selected,
        target: *target,
        parent: *parent,
        track,
        limits,
    };
    match change {
        NodeShape::Add { pos, value } => tracked_node_add(&ctx, *pos, value, next_id),
        NodeShape::Remove { expect }
            if doc.is(*target, W, "p") || doc.is(*target, W, "tr") || doc.is(*target, W, "tbl") =>
        {
            tracked_node_remove_block(&ctx, *expect, next_id)
        }
        NodeShape::Replace { value, expect } if doc.is(*target, W, "p") => {
            tracked_node_replace_paragraph(&ctx, value, *expect, next_id)
        }
        NodeShape::Replace { value, expect }
            if doc.is(*target, W, "pPr")
                || (doc.is(*target, W, "rPr") && parent.is_some_and(|p| doc.is(p, W, "r"))) =>
        {
            tracked_node_replace_props(&ctx, value, *expect, next_id)
        }
        _ => node::rewrites(tree, edit, selected, change, limits),
    }
}

fn tracked_node_add(
    ctx: &NodeTrackCtx<'_>,
    pos: Option<Position>,
    value: &str,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
) -> Result<Vec<Rewrite>, PatchFault> {
    let doc = ctx.tree.doc;
    let pos = pos.ok_or(PatchFault::Shape(ShapeFault::NoPos))?;
    let scope = match pos {
        Position::Before | Position::After => ctx.parent.ok_or(PatchFault::RootElement)?,
        Position::Prepend | Position::Append => ctx.target,
    };
    let fragment = build::fragment(value, &doc.namespaces_in_scope(scope), ctx.limits)
        .map_err(PatchFault::XmlNotValid)?;
    let parsed = fragment.document();
    let elements: Vec<NodeId> = fragment
        .nodes()
        .iter()
        .copied()
        .filter(|&n| parsed.element(n).is_some())
        .collect();
    if elements.is_empty() {
        return node::rewrites(
            ctx.tree,
            ctx.edit,
            ctx.selected,
            &NodeShape::Add {
                pos: Some(pos),
                value,
            },
            ctx.limits,
        );
    }
    let is_para_inline = matches!(pos, Position::Prepend | Position::Append)
        && doc.is(ctx.target, W, "p")
        && elements.iter().all(|&n| !parsed.is(n, W, "pPr"));
    if elements.iter().all(|&n| parsed.is(n, W, "r")) || is_para_inline {
        let w = super::build::prefix(doc, ctx.target)?;
        let fragment = Written {
            doc: parsed,
            bytes: value.as_bytes(),
        };
        let wrapped =
            wrap_inserted_children(&fragment, &elements, &w, ctx.track.stamp(), next_id, 0)?;
        return node::rewrites(
            ctx.tree,
            ctx.edit,
            ctx.selected,
            &NodeShape::Add {
                pos: Some(pos),
                value: &wrapped,
            },
            ctx.limits,
        );
    }
    if !elements
        .iter()
        .all(|&n| parsed.is(n, W, "p") || parsed.is(n, W, "tr") || parsed.is(n, W, "tbl"))
    {
        return node::rewrites(
            ctx.tree,
            ctx.edit,
            ctx.selected,
            &NodeShape::Add {
                pos: Some(pos),
                value,
            },
            ctx.limits,
        );
    }
    let mut tracked_xml = String::new();
    let fragment = Written {
        doc: parsed,
        bytes: value.as_bytes(),
    };
    let stamp = ctx.track.stamp();
    for elem in elements {
        if parsed.is(elem, W, "p") {
            tracked_xml.push_str(&mark_inserted_paragraph(
                &fragment, elem, stamp, next_id, 0,
            )?);
        } else if parsed.is(elem, W, "tr") {
            tracked_xml.push_str(&mark_tracked_row(
                &fragment, elem, "ins", stamp, next_id, 0,
            )?);
        } else {
            tracked_xml.push_str(&mark_tracked_table(
                &fragment, elem, "ins", stamp, next_id, 0,
            )?);
        }
    }
    ctx.tree.checked_span(ctx.target)?;
    let (place, side) = node::added_at(ctx.tree.key(ctx.target), pos);
    Ok(vec![Rewrite::new(ctx.edit, place, tracked_xml).on(side)])
}

fn tracked_node_remove_block(
    ctx: &NodeTrackCtx<'_>,
    expect: Option<&str>,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
) -> Result<Vec<Rewrite>, PatchFault> {
    if ctx.parent.is_none() {
        return Err(PatchFault::RootElement);
    }
    node::check_expect_element(ctx.tree.doc, ctx.target, expect, ctx.limits)?;
    ctx.tree.checked_span(ctx.target)?;
    let (part, key, stamp) = (ctx.tree.part, ctx.tree.key(ctx.target), ctx.track.stamp());
    let xml = if ctx.tree.doc.is(ctx.target, W, "p") {
        mark_deleted_paragraph(part, key, stamp, next_id, 0)?
    } else if ctx.tree.doc.is(ctx.target, W, "tr") {
        mark_tracked_row(part, key, "del", stamp, next_id, 0)?
    } else {
        mark_tracked_table(part, key, "del", stamp, next_id, 0)?
    };
    Ok(vec![Rewrite::node(ctx.edit, ctx.tree.key(ctx.target), xml)])
}

fn parse_replacement_element(
    ctx: &NodeTrackCtx<'_>,
    value: &str,
    expect: Option<&str>,
    expected_local: &str,
) -> Result<Option<(f_office_xml::Fragment, NodeId)>, PatchFault> {
    let doc = ctx.tree.doc;
    let parent_node = ctx.parent.ok_or(PatchFault::RootElement)?;
    node::check_expect_element(doc, ctx.target, expect, ctx.limits)?;
    let fragment = build::fragment(value, &doc.namespaces_in_scope(parent_node), ctx.limits)
        .map_err(PatchFault::XmlNotValid)?;
    let parsed = fragment.document();
    let elems: Vec<NodeId> = fragment
        .nodes()
        .iter()
        .copied()
        .filter(|&n| !matches!(parsed.kind(n), Some(NodeKind::Text(t)) if t.trim().is_empty()))
        .collect();
    let [new_node] = elems.as_slice() else {
        return Ok(None);
    };
    let node_id = *new_node;
    if !parsed.is(node_id, W, expected_local) {
        return Ok(None);
    }
    Ok(Some((fragment, node_id)))
}

fn tracked_node_replace_paragraph(
    ctx: &NodeTrackCtx<'_>,
    value: &str,
    expect: Option<&str>,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
) -> Result<Vec<Rewrite>, PatchFault> {
    let Some((fragment, new_para)) = parse_replacement_element(ctx, value, expect, "p")? else {
        return node::rewrites(
            ctx.tree,
            ctx.edit,
            ctx.selected,
            &NodeShape::Replace { value, expect },
            ctx.limits,
        );
    };
    let stamp = ctx.track.stamp();
    let key = ctx.tree.key(ctx.target);
    let deleted = mark_deleted_paragraph(ctx.tree.part, key, stamp, next_id, 0)?;
    let new = Written {
        doc: fragment.document(),
        bytes: value.as_bytes(),
    };
    let inserted = mark_inserted_paragraph(&new, new_para, stamp, next_id, 0)?;
    ctx.tree.checked_span(ctx.target)?;
    Ok(vec![Rewrite::node(
        ctx.edit,
        ctx.tree.key(ctx.target),
        format!("{deleted}{inserted}"),
    )])
}

fn tracked_node_replace_props(
    ctx: &NodeTrackCtx<'_>,
    value: &str,
    expect: Option<&str>,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
) -> Result<Vec<Rewrite>, PatchFault> {
    let doc = ctx.tree.doc;
    let is_ppr = doc.is(ctx.target, W, "pPr");
    let expected_local = if is_ppr { "pPr" } else { "rPr" };
    let Some((fragment, new_node)) = parse_replacement_element(ctx, value, expect, expected_local)?
    else {
        return node::rewrites(
            ctx.tree,
            ctx.edit,
            ctx.selected,
            &NodeShape::Replace { value, expect },
            ctx.limits,
        );
    };
    let parsed = fragment.document();
    let w = prefix(doc, ctx.target)?;
    let attrs = track_attrs(&w, next_id()?, ctx.track.stamp());
    let old_inner = original_props(ctx.tree.part, ctx.tree.key(ctx.target), is_ppr);
    let change_tag = if is_ppr { "pPrChange" } else { "rPrChange" };
    let change_xml = format!(
        "<{w}:{change_tag} {attrs}><{w}:{expected_local}>{old_inner}</{w}:{expected_local}></{w}:{change_tag}>"
    );
    let val_bytes = value.as_bytes();
    let new_span = parsed.span(new_node).unwrap_or(0..val_bytes.len());
    let new_xml = append_inside_element(value, val_bytes, &new_span, &change_xml);
    ctx.tree.checked_span(ctx.target)?;
    Ok(vec![Rewrite::node(
        ctx.edit,
        ctx.tree.key(ctx.target),
        new_xml,
    )])
}

fn append_inside_element(
    value: &str,
    val_bytes: &[u8],
    span: &Range<usize>,
    extra: &str,
) -> String {
    if let Some(wrapped) = wrap_empty(val_bytes, span, extra) {
        let before = value.get(..span.start).unwrap_or_default();
        let after = value.get(span.end..).unwrap_or_default();
        format!("{before}{wrapped}{after}")
    } else {
        let end_start = end_tag_start(val_bytes, span);
        let before = value.get(..end_start).unwrap_or_default();
        let after = value.get(end_start..).unwrap_or_default();
        format!("{before}{extra}{after}")
    }
}

/// Wraps an inserted picture paragraph (from `build::paragraph`) with tracked paragraph-mark and
/// run insertions.
pub(super) fn wrap_inserted_paragraph_xml(
    xml: &str,
    doc_scope: &[(String, String)],
    track: &TrackChanges,
    limits: &XmlLimits,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
) -> Result<String, PatchFault> {
    let fragment = build::fragment(xml, doc_scope, limits).map_err(PatchFault::NewXml)?;
    let parsed = fragment.document();
    let Some(&para) = fragment.nodes().iter().find(|&&n| parsed.is(n, W, "p")) else {
        return Ok(xml.to_owned());
    };
    let new = Written {
        doc: parsed,
        bytes: xml.as_bytes(),
    };
    mark_inserted_paragraph(&new, para, track.stamp(), next_id, 0)
}
