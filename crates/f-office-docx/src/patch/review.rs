//! Accepting and rejecting tracked changes (`Verb::Accept` and `Verb::Reject`) on a single
//! revision (`At::Revision(id)`) or all revisions (`At::AllRevisions`) in an XML part.

use std::collections::BTreeSet;

use f_office_xml::{Document, NodeId};

use super::build::{prefix, start_tag_end};
use super::revisions::{open_and_close_tags, rename_element_tags};
use super::tree::Tree;
use super::{PatchFault, Splice};
use crate::ns::W;

/// Range-marker elements associated with moves or custom XML revisions, removed when accepting
/// or rejecting all revisions.
const RANGE_MARKERS: [&str; 8] = [
    "moveFromRangeStart",
    "moveFromRangeEnd",
    "moveToRangeStart",
    "moveToRangeEnd",
    "customXmlInsRangeStart",
    "customXmlInsRangeEnd",
    "customXmlDelRangeStart",
    "customXmlDelRangeEnd",
];

/// Property-change record elements paired with their parent element local name.
const PR_CHANGES: [(&str, &str); 7] = [
    ("pPrChange", "pPr"),
    ("rPrChange", "rPr"),
    ("sectPrChange", "sectPr"),
    ("tblPrChange", "tblPr"),
    ("tblPrExChange", "tblPrEx"),
    ("trPrChange", "trPr"),
    ("tcPrChange", "tcPr"),
];

/// Standalone revision record elements removed on accept or reject.
const RECORD_ONLY: [&str; 5] = [
    "tblGridChange",
    "numberingChange",
    "cellIns",
    "cellDel",
    "cellMerge",
];

/// Every local name in WordprocessingML that represents a tracked revision element.
pub(super) const REVISION_LOCALS: [&str; 24] = [
    "ins",
    "del",
    "moveFrom",
    "moveTo",
    "pPrChange",
    "rPrChange",
    "sectPrChange",
    "tblPrChange",
    "tblPrExChange",
    "tblGridChange",
    "trPrChange",
    "tcPrChange",
    "numberingChange",
    "cellIns",
    "cellDel",
    "cellMerge",
    "moveFromRangeStart",
    "moveFromRangeEnd",
    "moveToRangeStart",
    "moveToRangeEnd",
    "customXmlInsRangeStart",
    "customXmlInsRangeEnd",
    "customXmlDelRangeStart",
    "customXmlDelRangeEnd",
];

/// Context shared across review splice collection and element rewrites.
#[derive(Clone, Copy)]
struct ReviewCtx<'a> {
    target_id: Option<&'a str>,
    accept: bool,
    dropped_comments: &'a BTreeSet<String>,
}

/// Plans surgical splices that accept (`accept == true`) or reject (`accept == false`) either
/// the revision matching `target_id` or all revisions (`target_id.is_none()`) in `tree`.
pub(super) fn review_splices(
    tree: &Tree<'_>,
    edit: usize,
    target_id: Option<&str>,
    accept: bool,
) -> Result<Vec<Splice>, PatchFault> {
    let doc = tree.doc;
    let root = doc.root().map_err(PatchFault::PartNotXml)?;
    if let Some(id) = target_id
        && !has_revision_id(doc, root, id)
    {
        return Err(PatchFault::NoRevision(id.to_owned()));
    }
    let dropped_comments = collect_dropped_comment_ids(doc, root, target_id, accept);
    let ctx = ReviewCtx {
        target_id,
        accept,
        dropped_comments: &dropped_comments,
    };
    let mut splices = Vec::new();
    collect_splices(tree, edit, root, ctx, &mut splices)?;
    Ok(splices)
}

/// Collects comment IDs whose `<w:commentReference>` lies strictly inside revisions/rows/tables
/// removed by this review action so any orphaned `<w:commentRangeStart>` / `<w:commentRangeEnd>`
/// left outside the revision wrapper is stripped alongside it.
fn collect_dropped_comment_ids(
    doc: &Document,
    root: NodeId,
    target_id: Option<&str>,
    accept: bool,
) -> BTreeSet<String> {
    let mut removed = BTreeSet::new();
    let mut surviving = BTreeSet::new();
    walk_comment_refs(
        doc,
        root,
        target_id,
        accept,
        false,
        &mut removed,
        &mut surviving,
    );
    removed.difference(&surviving).cloned().collect()
}

fn walk_comment_refs(
    doc: &Document,
    node: NodeId,
    target_id: Option<&str>,
    accept: bool,
    in_removed: bool,
    removed: &mut BTreeSet<String>,
    surviving: &mut BTreeSet<String>,
) {
    let drops_here = in_removed || node_drops_content(doc, node, target_id, accept);
    if doc.is(node, W, "commentReference")
        && let Some(id) = doc.attribute(node, Some(W), "id")
    {
        if drops_here {
            removed.insert(id.to_owned());
        } else {
            surviving.insert(id.to_owned());
        }
    }
    for child in doc.child_elements(node) {
        walk_comment_refs(
            doc, child, target_id, accept, drops_here, removed, surviving,
        );
    }
}

fn is_deletion_element(local: &str) -> bool {
    local == "del" || local == "moveFrom"
}

fn node_drops_content(doc: &Document, node: NodeId, target_id: Option<&str>, accept: bool) -> bool {
    if doc.is(node, W, "tr") && row_is_removed(doc, node, target_id, accept) {
        return true;
    }
    if doc.is(node, W, "tbl") && table_is_removed(doc, node, target_id, accept) {
        return true;
    }
    if is_revision_element(doc, node) && matches_target(doc, node, target_id) {
        let local = doc.element(node).map_or("", |e| e.name.local);
        let is_ins = crate::revisions::is_insertion_element(local);
        let is_del = is_deletion_element(local);
        return (!accept && is_ins) || (accept && is_del);
    }
    false
}

fn is_dropped_comment_anchor(doc: &Document, node: NodeId, ctx: ReviewCtx<'_>) -> bool {
    (doc.is(node, W, "commentRangeStart") || doc.is(node, W, "commentRangeEnd"))
        && doc
            .attribute(node, Some(W), "id")
            .is_some_and(|id| ctx.dropped_comments.contains(id))
}

/// Returns whether any tracked revision element below `root` carries `w:id == id`.
fn has_revision_id(doc: &Document, root: NodeId, id: &str) -> bool {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if is_revision_element(doc, node) && doc.attribute(node, Some(W), "id") == Some(id) {
            return true;
        }
        stack.extend(doc.child_elements(node));
    }
    false
}

fn is_revision_element(doc: &Document, node: NodeId) -> bool {
    REVISION_LOCALS.iter().any(|local| doc.is(node, W, local))
}

fn matches_target(doc: &Document, node: NodeId, target_id: Option<&str>) -> bool {
    match target_id {
        None => true,
        Some(id) => doc.attribute(node, Some(W), "id") == Some(id),
    }
}

/// Whether the subtree rooted at `node` contains any revision matching `ctx.target_id` or an
/// orphaned comment anchor whose reference is dropped.
fn subtree_matches(doc: &Document, node: NodeId, ctx: ReviewCtx<'_>) -> bool {
    let mut stack = vec![node];
    while let Some(cur) = stack.pop() {
        if (is_revision_element(doc, cur) && matches_target(doc, cur, ctx.target_id))
            || is_dropped_comment_anchor(doc, cur, ctx)
        {
            return true;
        }
        stack.extend(doc.child_elements(cur));
    }
    false
}

/// Whether `node` is a block container whose paragraph children may merge when a paragraph mark is
/// accepted as deleted or rejected as inserted.
fn is_block_container(doc: &Document, node: NodeId) -> bool {
    [
        "body",
        "tc",
        "txbxContent",
        "hdr",
        "ftr",
        "footnote",
        "endnote",
        "comment",
        "sdtContent",
    ]
    .iter()
    .any(|local| doc.is(node, W, local))
}

/// Walks down to the minimal subtrees that need rewriting and emits surgical splices without
/// modifying any untouched sibling bytes.
fn collect_splices(
    tree: &Tree<'_>,
    edit: usize,
    node: NodeId,
    ctx: ReviewCtx<'_>,
    out: &mut Vec<Splice>,
) -> Result<(), PatchFault> {
    let doc = tree.doc;
    if !subtree_matches(doc, node, ctx) {
        return Ok(());
    }
    if is_dropped_comment_anchor(doc, node, ctx) {
        out.push(Splice::new(edit, tree.checked_span(node)?, String::new()));
        return Ok(());
    }
    if is_block_container(doc, node)
        && has_merging_paragraph_mark(doc, node, ctx.target_id, ctx.accept)
    {
        let rewritten = rewrite_block_container(tree, node, ctx)?;
        out.push(Splice::new(edit, tree.checked_span(node)?, rewritten));
        return Ok(());
    }
    if doc.is(node, W, "tr") && row_is_removed(doc, node, ctx.target_id, ctx.accept) {
        out.push(Splice::new(edit, tree.checked_span(node)?, String::new()));
        return Ok(());
    }
    if doc.is(node, W, "tbl") && table_is_removed(doc, node, ctx.target_id, ctx.accept) {
        out.push(Splice::new(edit, tree.checked_span(node)?, String::new()));
        return Ok(());
    }
    if let Some(rewritten) = try_rewrite_node_splice(tree, node, ctx)? {
        out.push(Splice::new(edit, tree.checked_span(node)?, rewritten));
        return Ok(());
    }
    for child in doc.child_elements(node) {
        collect_splices(tree, edit, child, ctx, out)?;
    }
    Ok(())
}

fn try_rewrite_node_splice(
    tree: &Tree<'_>,
    node: NodeId,
    ctx: ReviewCtx<'_>,
) -> Result<Option<String>, PatchFault> {
    let doc = tree.doc;
    if is_pr_with_matching_change(doc, node, ctx.target_id) {
        return Ok(Some(rewrite_element(tree, node, ctx)?));
    }
    if is_revision_element(doc, node) && matches_target(doc, node, ctx.target_id) {
        return Ok(Some(rewrite_revision(tree, node, ctx)?));
    }
    if (doc.is(node, W, "ins") || doc.is(node, W, "moveTo")) && subtree_matches(doc, node, ctx) {
        return Ok(Some(rewrite_element(tree, node, ctx)?));
    }
    Ok(None)
}

/// Whether `container` directly contains a paragraph whose mark deletion (on accept) or mark
/// insertion (on reject) matches `target_id`.
fn has_merging_paragraph_mark(
    doc: &Document,
    container: NodeId,
    target_id: Option<&str>,
    accept: bool,
) -> bool {
    doc.child_elements(container)
        .any(|child| doc.is(child, W, "p") && para_mark_dissolves(doc, child, target_id, accept))
}

fn para_mark_dissolves(
    doc: &Document,
    para: NodeId,
    target_id: Option<&str>,
    accept: bool,
) -> bool {
    let Some(ppr) = doc.child(para, W, "pPr") else {
        return false;
    };
    let Some(rpr) = doc.child(ppr, W, "rPr") else {
        return false;
    };
    let locals: [&str; 2] = if accept {
        ["del", "moveFrom"]
    } else {
        ["ins", "moveTo"]
    };
    doc.child_elements(rpr)
        .any(|m| locals.iter().any(|l| doc.is(m, W, l)) && matches_target(doc, m, target_id))
}

fn row_is_removed(doc: &Document, row: NodeId, target_id: Option<&str>, accept: bool) -> bool {
    let Some(trpr) = doc.child(row, W, "trPr") else {
        return false;
    };
    let locals: [&str; 2] = if accept {
        ["del", "moveFrom"]
    } else {
        ["ins", "moveTo"]
    };
    doc.child_elements(trpr)
        .any(|m| locals.iter().any(|l| doc.is(m, W, l)) && matches_target(doc, m, target_id))
}

fn table_is_removed(doc: &Document, tbl: NodeId, target_id: Option<&str>, accept: bool) -> bool {
    let mut has_row = false;
    for child in doc.child_elements(tbl) {
        if doc.is(child, W, "tr") {
            has_row = true;
            if !row_is_removed(doc, child, target_id, accept) {
                return false;
            }
        }
    }
    has_row
}

fn is_pr_with_matching_change(doc: &Document, node: NodeId, target_id: Option<&str>) -> bool {
    PR_CHANGES.iter().any(|&(change_local, parent_local)| {
        doc.is(node, W, parent_local)
            && doc
                .child(node, W, change_local)
                .is_some_and(|ch| matches_target(doc, ch, target_id))
    })
}

/// Rewritten block child of a container (`w:body`, `w:tc`, etc.) prior to paragraph merging.
struct BlockEntry {
    is_p: bool,
    is_tbl: bool,
    dissolves: bool,
    xml: String,
    inner_without_ppr: String,
}

/// Rewrites a block container (`w:body`, `w:tc`, etc.) handling paragraph-mark merges cleanly.
fn rewrite_block_container(
    tree: &Tree<'_>,
    container: NodeId,
    ctx: ReviewCtx<'_>,
) -> Result<String, PatchFault> {
    let doc = tree.doc;
    let span = tree.checked_span(container)?;
    let w = prefix(doc, container).unwrap_or_else(|_| "w".to_owned());
    let local = doc.element(container).map_or("body", |e| e.name.local);
    let (open_tag, close_tag) = open_and_close_tags(tree.bytes, &span, &w, local);

    let entries = build_block_entries(tree, container, ctx)?;
    let is_cell = doc.is(container, W, "tc");
    let out_parts = merge_block_entries(&entries, ctx.accept, is_cell, &w);

    let mut out = open_tag;
    for part in out_parts {
        out.push_str(&part);
    }
    out.push_str(&close_tag);
    Ok(out)
}

fn build_block_entries(
    tree: &Tree<'_>,
    container: NodeId,
    ctx: ReviewCtx<'_>,
) -> Result<Vec<BlockEntry>, PatchFault> {
    let doc = tree.doc;
    let mut entries = Vec::new();
    for child in doc.child_elements(container) {
        let is_p = doc.is(child, W, "p");
        let is_tbl = !is_p && doc.is(child, W, "tbl");
        if is_tbl && table_is_removed(doc, child, ctx.target_id, ctx.accept) {
            continue;
        }
        let dissolves = is_p && para_mark_dissolves(doc, child, ctx.target_id, ctx.accept);
        let xml = rewrite_element(tree, child, ctx)?;
        let inner_without_ppr = if dissolves {
            rewrite_paragraph_content_only(tree, child, ctx)?
        } else {
            String::new()
        };
        entries.push(BlockEntry {
            is_p,
            is_tbl,
            dissolves,
            xml,
            inner_without_ppr,
        });
    }
    Ok(entries)
}

fn merge_block_entries(
    entries: &[BlockEntry],
    accept: bool,
    is_cell: bool,
    w: &str,
) -> Vec<String> {
    let mut pending_content = String::new();
    let mut emitted_paragraphs = 0usize;
    let mut out_parts = Vec::with_capacity(entries.len());

    for (idx, entry) in entries.iter().enumerate() {
        if entry.is_p && entry.dissolves {
            let next_block = entries
                .get(idx + 1..)
                .unwrap_or_default()
                .iter()
                .find(|e| e.is_p || e.is_tbl);
            merge_dissolving_entry(
                entry,
                next_block,
                accept,
                is_cell,
                &mut pending_content,
                &mut emitted_paragraphs,
                &mut out_parts,
            );
            continue;
        }
        if entry.is_p {
            let merged = prepend_into_paragraph(&entry.xml, &pending_content);
            pending_content.clear();
            out_parts.push(merged);
            emitted_paragraphs += 1;
        } else {
            out_parts.push(entry.xml.clone());
        }
    }

    if is_cell && emitted_paragraphs == 0 {
        out_parts.push(format!("<{w}:p/>"));
    }
    out_parts
}

fn merge_dissolving_entry(
    entry: &BlockEntry,
    next_block: Option<&BlockEntry>,
    accept: bool,
    is_cell: bool,
    pending_content: &mut String,
    emitted_paragraphs: &mut usize,
    out_parts: &mut Vec<String>,
) {
    if next_block.is_some_and(|next| next.is_p) {
        pending_content.push_str(&entry.inner_without_ppr);
        return;
    }
    let has_content = !pending_content.is_empty() || !entry.inner_without_ppr.trim().is_empty();
    let drop_empty = next_block.is_some_and(|next| next.is_tbl)
        || (!accept && (*emitted_paragraphs > 0 || !is_cell));
    if !has_content && drop_empty {
        return;
    }
    let merged = prepend_into_paragraph(&entry.xml, pending_content);
    pending_content.clear();
    out_parts.push(merged);
    *emitted_paragraphs += 1;
}

/// Inserts `prefix_xml` right after `<w:pPr>...</w:pPr>` (or after `<w:p ...>`) in `para_xml`.
fn prepend_into_paragraph(para_xml: &str, prefix_xml: &str) -> String {
    if prefix_xml.is_empty() {
        return para_xml.to_owned();
    }
    let bytes = para_xml.as_bytes();
    let span = 0..bytes.len();
    let open_end = start_tag_end(bytes, 0);
    if open_end == bytes.len() && bytes.get(open_end.saturating_sub(2)) == Some(&b'/') {
        let (open_tag, close_tag) = open_and_close_tags(bytes, &span, "w", "p");
        return format!("{open_tag}{prefix_xml}{close_tag}");
    }
    // Check if the first child element is `<...:pPr`.
    let rest = para_xml.get(open_end..).unwrap_or_default();
    let trimmed = rest.trim_start();
    let ws = rest.len().saturating_sub(trimmed.len());
    let insert_at = if is_ppr_start(trimmed) {
        find_ppr_end(bytes, open_end + ws).unwrap_or(open_end)
    } else {
        open_end
    };
    let before = para_xml.get(..insert_at).unwrap_or_default();
    let after = para_xml.get(insert_at..).unwrap_or_default();
    format!("{before}{prefix_xml}{after}")
}

fn is_ppr_start(s: &str) -> bool {
    let Some(after_lt) = s.strip_prefix('<') else {
        return false;
    };
    let name_end = after_lt
        .find(|c: char| c.is_whitespace() || matches!(c, '/' | '>'))
        .unwrap_or(after_lt.len());
    let qname = after_lt.get(..name_end).unwrap_or_default();
    qname == "pPr" || qname.ends_with(":pPr")
}

fn find_ppr_end(bytes: &[u8], start: usize) -> Option<usize> {
    let open_end = start_tag_end(bytes, start);
    if bytes.get(open_end.saturating_sub(2)) == Some(&b'/') {
        return Some(open_end);
    }
    // Find matching </...:pPr> accounting for possible nested <...:pPr> inside pPrChange.
    let s = std::str::from_utf8(bytes.get(open_end..)?).ok()?;
    let mut depth = 1isize;
    let mut pos = 0usize;
    while let Some(rel) = s.get(pos..)?.find('<') {
        let abs_start = open_end + pos + rel;
        let abs_end = start_tag_end(bytes, abs_start);
        let tag = std::str::from_utf8(bytes.get(abs_start..abs_end)?).ok()?;
        depth += ppr_tag_depth_delta(tag);
        if depth <= 0 {
            return Some(abs_end);
        }
        pos = abs_end.saturating_sub(open_end);
    }
    None
}

fn ppr_tag_depth_delta(tag: &str) -> isize {
    let is_close = tag.starts_with("</");
    let after = tag.get(if is_close { 2 } else { 1 }..).unwrap_or_default();
    let name_end = after
        .find(|c: char| c.is_whitespace() || matches!(c, '/' | '>'))
        .unwrap_or(after.len());
    let qname = after.get(..name_end).unwrap_or_default();
    if qname != "pPr" && !qname.ends_with(":pPr") {
        return 0;
    }
    if is_close {
        -1
    } else {
        isize::from(!tag.ends_with("/>"))
    }
}

/// Rewrites only the non-`pPr` children of `para`.
fn rewrite_paragraph_content_only(
    tree: &Tree<'_>,
    para: NodeId,
    ctx: ReviewCtx<'_>,
) -> Result<String, PatchFault> {
    let doc = tree.doc;
    let mut out = String::new();
    for child in doc.child_elements(para) {
        if doc.is(child, W, "pPr") {
            continue;
        }
        out.push_str(&rewrite_element(tree, child, ctx)?);
    }
    Ok(out)
}

/// Rewrites an arbitrary XML element, preserving untouched subtrees byte-for-byte.
fn rewrite_element(
    tree: &Tree<'_>,
    node: NodeId,
    ctx: ReviewCtx<'_>,
) -> Result<String, PatchFault> {
    let doc = tree.doc;
    let span = tree.checked_span(node)?;
    if !subtree_matches(doc, node, ctx) {
        return Ok(tree.text(span));
    }
    if is_dropped_comment_anchor(doc, node, ctx) {
        return Ok(String::new());
    }
    if is_block_container(doc, node)
        && has_merging_paragraph_mark(doc, node, ctx.target_id, ctx.accept)
    {
        return rewrite_block_container(tree, node, ctx);
    }
    if doc.is(node, W, "tr") && row_is_removed(doc, node, ctx.target_id, ctx.accept) {
        return Ok(String::new());
    }
    if doc.is(node, W, "tbl") && table_is_removed(doc, node, ctx.target_id, ctx.accept) {
        return Ok(String::new());
    }
    if is_pr_with_matching_change(doc, node, ctx.target_id) {
        return rewrite_pr_element(tree, node, ctx);
    }
    if is_revision_element(doc, node) && matches_target(doc, node, ctx.target_id) {
        return rewrite_revision(tree, node, ctx);
    }
    // Recurse into children while preserving exact surrounding tags.
    let w = prefix(doc, node).unwrap_or_else(|_| "w".to_owned());
    let local = doc.element(node).map_or("", |e| e.name.local);
    let (open_tag, close_tag) = open_and_close_tags(tree.bytes, &span, &w, local);
    let mut inner = String::new();
    for &child in doc.children(node) {
        if doc.element(child).is_some() {
            inner.push_str(&rewrite_element(tree, child, ctx)?);
        } else if let Ok(child_span) = doc.span(child) {
            inner.push_str(&tree.text(child_span));
        }
    }
    // If an enclosing wrapper became empty after removing revisions inside it, drop it.
    if (doc.is(node, W, "ins")
        || doc.is(node, W, "moveTo")
        || doc.is(node, W, "fldSimple")
        || doc.is(node, W, "hyperlink"))
        && inner.trim().is_empty()
    {
        return Ok(String::new());
    }
    Ok(format!("{open_tag}{inner}{close_tag}"))
}

/// Rewrites a `<w:*Pr>` element whose `<w:*PrChange>` child matches `ctx.target_id`.
fn rewrite_pr_element(
    tree: &Tree<'_>,
    pr_node: NodeId,
    ctx: ReviewCtx<'_>,
) -> Result<String, PatchFault> {
    let doc = tree.doc;
    let span = tree.checked_span(pr_node)?;
    let local = doc.element(pr_node).map_or("pPr", |e| e.name.local);
    let change_local = PR_CHANGES
        .iter()
        .find(|&&(_, p)| p == local)
        .map_or("pPrChange", |&(c, _)| c);
    let w = prefix(doc, pr_node).unwrap_or_else(|_| "w".to_owned());
    let (open_tag, close_tag) = open_and_close_tags(tree.bytes, &span, &w, local);

    if ctx.accept {
        let mut inner = String::new();
        for child in doc.child_elements(pr_node) {
            if doc.is(child, W, change_local) && matches_target(doc, child, ctx.target_id) {
                continue;
            }
            inner.push_str(&rewrite_element(tree, child, ctx)?);
        }
        return Ok(format!("{open_tag}{inner}{close_tag}"));
    }

    // Reject: restore the saved `<w:*Pr>` snapshot from inside `<w:*PrChange>`.
    let Some(change_node) = doc
        .child(pr_node, W, change_local)
        .filter(|&ch| matches_target(doc, ch, ctx.target_id))
    else {
        return Ok(tree.text(span));
    };
    let saved_inner = doc.child(change_node, W, local).map_or_default(|saved| {
        let mut s = String::new();
        for child in doc.child_elements(saved) {
            if let Ok(sp) = doc.span(child) {
                s.push_str(&tree.text(sp));
            }
        }
        s
    });
    if local == "pPr" {
        // CT_PPrChange/w:pPr holds CT_PPrBase only; preserve current rPr (rejected) and sectPr.
        let mut tail = String::new();
        for child in doc.child_elements(pr_node) {
            if doc.is(child, W, "rPr") || doc.is(child, W, "sectPr") {
                tail.push_str(&rewrite_element(tree, child, ctx)?);
            }
        }
        return Ok(format!("{open_tag}{saved_inner}{tail}{close_tag}"));
    }
    Ok(format!("{open_tag}{saved_inner}{close_tag}"))
}

/// Rewrites a single matching tracked-change element under `ctx.accept` or reject.
fn rewrite_revision(
    tree: &Tree<'_>,
    node: NodeId,
    ctx: ReviewCtx<'_>,
) -> Result<String, PatchFault> {
    let doc = tree.doc;
    let local = doc.element(node).map_or("", |e| e.name.local);
    if RANGE_MARKERS.contains(&local) || RECORD_ONLY.contains(&local) {
        return Ok(String::new());
    }
    if PR_CHANGES.iter().any(|&(c, _)| c == local) {
        return Ok(String::new());
    }
    let is_ins = crate::revisions::is_insertion_element(local);
    let is_del = is_deletion_element(local);

    if is_ins {
        if ctx.accept {
            // Unwrap insertion: recursively process inner children (so nested w:del is handled).
            let mut inner = String::new();
            for &child in doc.children(node) {
                if doc.element(child).is_some() {
                    inner.push_str(&rewrite_element(tree, child, ctx)?);
                } else if let Ok(child_span) = doc.span(child) {
                    inner.push_str(&tree.text(child_span));
                }
            }
            return Ok(inner);
        }
        // Reject insertion: remove the entire wrapper and everything inside it.
        return Ok(String::new());
    }

    if is_del {
        if ctx.accept {
            // Accept deletion: remove completely.
            return Ok(String::new());
        }
        // Reject deletion: unwrap and convert w:delText -> w:t, w:delInstrText -> w:instrText.
        let mut inner = String::new();
        for &child in doc.children(node) {
            if doc.element(child).is_some() {
                inner.push_str(&unwrap_deleted_child(tree, child, ctx)?);
            } else if let Ok(child_span) = doc.span(child) {
                inner.push_str(&tree.text(child_span));
            }
        }
        return Ok(inner);
    }

    Ok(String::new())
}

/// Rewrites a child inside a rejected `<w:del>` / `<w:moveFrom>`, converting `<w:delText>` to
/// `<w:t>` and `<w:delInstrText>` to `<w:instrText>` while preserving all other bytes.
fn unwrap_deleted_child(
    tree: &Tree<'_>,
    node: NodeId,
    ctx: ReviewCtx<'_>,
) -> Result<String, PatchFault> {
    let doc = tree.doc;
    let span = tree.checked_span(node)?;
    if is_dropped_comment_anchor(doc, node, ctx) {
        return Ok(String::new());
    }
    if doc.is(node, W, "delText") {
        return Ok(rename_element_tags(tree.bytes, &span, "delText", "t"));
    }
    if doc.is(node, W, "delInstrText") {
        return Ok(rename_element_tags(
            tree.bytes,
            &span,
            "delInstrText",
            "instrText",
        ));
    }
    if is_revision_element(doc, node) && matches_target(doc, node, ctx.target_id) {
        return rewrite_revision(
            tree,
            node,
            ReviewCtx {
                accept: false,
                ..ctx
            },
        );
    }
    if doc.child_elements(node).next().is_none() {
        return Ok(tree.text(span));
    }
    let w = prefix(doc, node).unwrap_or_else(|_| "w".to_owned());
    let local = doc.element(node).map_or("", |e| e.name.local);
    let (open_tag, close_tag) = open_and_close_tags(tree.bytes, &span, &w, local);
    let mut inner = String::new();
    for &child in doc.children(node) {
        if doc.element(child).is_some() {
            inner.push_str(&unwrap_deleted_child(tree, child, ctx)?);
        } else if let Ok(child_span) = doc.span(child) {
            inner.push_str(&tree.text(child_span));
        }
    }
    Ok(format!("{open_tag}{inner}{close_tag}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepends_content_after_ppr_in_paragraph() {
        let p = r#"<w:p><w:pPr><w:pStyle w:val="Normal"/></w:pPr><w:r><w:t>B</w:t></w:r></w:p>"#;
        let out = prepend_into_paragraph(p, "<w:r><w:t>A</w:t></w:r>");
        assert_eq!(
            out,
            r#"<w:p><w:pPr><w:pStyle w:val="Normal"/></w:pPr><w:r><w:t>A</w:t></w:r><w:r><w:t>B</w:t></w:r></w:p>"#
        );
    }

    #[test]
    fn prepends_content_into_self_closing_paragraph() {
        let out = prepend_into_paragraph("<w:p/>", "<w:r><w:t>A</w:t></w:r>");
        assert_eq!(out, "<w:p><w:r><w:t>A</w:t></w:r></w:p>");
    }
}
