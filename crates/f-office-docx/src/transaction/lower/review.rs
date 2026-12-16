//! Accepting and rejecting tracked changes on one revision, by its ID, or on every revision of
//! an editable XML part: each smallest element that holds a matching revision written again,
//! with every other byte as the part holds it.

use std::collections::BTreeSet;

use f_office_xml::{Error as XmlError, NodeKey, XmlPart};

use super::rewrite::Rewrite;
use super::tags::{open_and_close_tags, rename_element_tags, start_tag_end};
use crate::ns::W;
use crate::source_tree::SourceTree;
use crate::transaction::markup::w_child;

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
pub(crate) const REVISION_LOCALS: [&str; 24] = [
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

/// Why a review of a part's tracked changes cannot be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReviewFault {
    /// The part has no root element.
    NoRoot(XmlError),
    /// No tracked change of the part has the ID.
    NoRevision(String),
}

/// What one review takes: the revision it acts on (all when none), whether it accepts or
/// rejects, and the comments whose references it drops.
#[derive(Clone, Copy)]
struct ReviewCtx<'a> {
    target_id: Option<&'a str>,
    accept: bool,
    dropped_comments: &'a BTreeSet<String>,
}

/// The rewrites of the operation `edit` that accept (`accept`) or reject the tracked change
/// `target_id`, or every tracked change when it is none, in the current version of `part`.
pub(crate) fn review(
    part: &XmlPart,
    edit: usize,
    target_id: Option<&str>,
    accept: bool,
) -> Result<Vec<Rewrite>, ReviewFault> {
    let root = part.root_element().map_err(ReviewFault::NoRoot)?;
    if let Some(id) = target_id
        && !has_revision_id(part, root, id)
    {
        return Err(ReviewFault::NoRevision(id.to_owned()));
    }
    let dropped_comments = collect_dropped_comment_ids(part, root, target_id, accept);
    let ctx = ReviewCtx {
        target_id,
        accept,
        dropped_comments: &dropped_comments,
    };
    let mut rewrites = Vec::new();
    collect_rewrites(part, edit, root, ctx, &mut rewrites);
    Ok(rewrites)
}

/// Collects comment IDs whose `<w:commentReference>` lies strictly inside revisions/rows/tables
/// removed by this review action so any orphaned `<w:commentRangeStart>` / `<w:commentRangeEnd>`
/// left outside the revision wrapper is stripped alongside it.
fn collect_dropped_comment_ids(
    part: &XmlPart,
    root: NodeKey,
    target_id: Option<&str>,
    accept: bool,
) -> BTreeSet<String> {
    let mut removed = BTreeSet::new();
    let mut surviving = BTreeSet::new();
    walk_comment_refs(
        part,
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
    part: &XmlPart,
    node: NodeKey,
    target_id: Option<&str>,
    accept: bool,
    in_removed: bool,
    removed: &mut BTreeSet<String>,
    surviving: &mut BTreeSet<String>,
) {
    let drops_here = in_removed || node_drops_content(part, node, target_id, accept);
    if part.is(node, W, "commentReference")
        && let Some(id) = part.attribute(node, Some(W), "id")
    {
        if drops_here {
            removed.insert(id.to_owned());
        } else {
            surviving.insert(id.to_owned());
        }
    }
    for child in part.element_children(node) {
        walk_comment_refs(
            part, child, target_id, accept, drops_here, removed, surviving,
        );
    }
}

fn is_deletion_element(local: &str) -> bool {
    local == "del" || local == "moveFrom"
}

fn local_name(part: &XmlPart, node: NodeKey) -> &str {
    part.name(node).map_or("", |name| name.local)
}

fn node_drops_content(
    part: &XmlPart,
    node: NodeKey,
    target_id: Option<&str>,
    accept: bool,
) -> bool {
    if part.is(node, W, "tr") && row_is_removed(part, node, target_id, accept) {
        return true;
    }
    if part.is(node, W, "tbl") && table_is_removed(part, node, target_id, accept) {
        return true;
    }
    if is_revision_element(part, node) && matches_target(part, node, target_id) {
        let local = local_name(part, node);
        let is_ins = crate::revisions::is_insertion_element(local);
        let is_del = is_deletion_element(local);
        return (!accept && is_ins) || (accept && is_del);
    }
    false
}

fn is_dropped_comment_anchor(part: &XmlPart, node: NodeKey, ctx: ReviewCtx<'_>) -> bool {
    (part.is(node, W, "commentRangeStart") || part.is(node, W, "commentRangeEnd"))
        && part
            .attribute(node, Some(W), "id")
            .is_some_and(|id| ctx.dropped_comments.contains(id))
}

/// Returns whether any tracked revision element below `root` carries `w:id == id`.
fn has_revision_id(part: &XmlPart, root: NodeKey, id: &str) -> bool {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if is_revision_element(part, node) && part.attribute(node, Some(W), "id") == Some(id) {
            return true;
        }
        stack.extend(part.element_children(node));
    }
    false
}

fn is_revision_element(part: &XmlPart, node: NodeKey) -> bool {
    REVISION_LOCALS.iter().any(|local| part.is(node, W, local))
}

fn matches_target(part: &XmlPart, node: NodeKey, target_id: Option<&str>) -> bool {
    match target_id {
        None => true,
        Some(id) => part.attribute(node, Some(W), "id") == Some(id),
    }
}

/// Whether the subtree rooted at `node` contains any revision matching `ctx.target_id` or an
/// orphaned comment anchor whose reference is dropped.
fn subtree_matches(part: &XmlPart, node: NodeKey, ctx: ReviewCtx<'_>) -> bool {
    let mut stack = vec![node];
    while let Some(cur) = stack.pop() {
        if (is_revision_element(part, cur) && matches_target(part, cur, ctx.target_id))
            || is_dropped_comment_anchor(part, cur, ctx)
        {
            return true;
        }
        stack.extend(part.element_children(cur));
    }
    false
}

/// Whether `node` is a block container whose paragraph children may merge when a paragraph mark is
/// accepted as deleted or rejected as inserted.
fn is_block_container(part: &XmlPart, node: NodeKey) -> bool {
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
    .any(|local| part.is(node, W, local))
}

/// The bytes of the node `node` in the current version of `part`, as text.
fn markup(part: &XmlPart, node: NodeKey) -> String {
    String::from_utf8_lossy(&part.node_bytes(node)).into_owned()
}

/// The start and end tag of the element `node` as written, the end tag of an empty element
/// made from its name.
fn tags(part: &XmlPart, node: NodeKey) -> (String, String) {
    let bytes = part.node_bytes(node);
    let w = part.name(node).and_then(|name| name.prefix).unwrap_or("w");
    open_and_close_tags(&bytes, &(0..bytes.len()), w, local_name(part, node))
}

/// Walks down to the minimal subtrees that need rewriting and gives a rewrite of each, without
/// changing any untouched sibling.
fn collect_rewrites(
    part: &XmlPart,
    edit: usize,
    node: NodeKey,
    ctx: ReviewCtx<'_>,
    out: &mut Vec<Rewrite>,
) {
    if !subtree_matches(part, node, ctx) {
        return;
    }
    if is_dropped_comment_anchor(part, node, ctx) {
        out.push(Rewrite::node(edit, node, String::new()));
        return;
    }
    if is_block_container(part, node)
        && has_merging_paragraph_mark(part, node, ctx.target_id, ctx.accept)
    {
        out.push(Rewrite::node(
            edit,
            node,
            rewrite_block_container(part, node, ctx),
        ));
        return;
    }
    if (part.is(node, W, "tr") && row_is_removed(part, node, ctx.target_id, ctx.accept))
        || (part.is(node, W, "tbl") && table_is_removed(part, node, ctx.target_id, ctx.accept))
    {
        out.push(Rewrite::node(edit, node, String::new()));
        return;
    }
    if let Some(rewritten) = try_rewrite_node(part, node, ctx) {
        out.push(Rewrite::node(edit, node, rewritten));
        return;
    }
    for child in part.element_children(node) {
        collect_rewrites(part, edit, child, ctx, out);
    }
}

fn try_rewrite_node(part: &XmlPart, node: NodeKey, ctx: ReviewCtx<'_>) -> Option<String> {
    if is_pr_with_matching_change(part, node, ctx.target_id) {
        return Some(rewrite_element(part, node, ctx));
    }
    if is_revision_element(part, node) && matches_target(part, node, ctx.target_id) {
        return Some(rewrite_revision(part, node, ctx));
    }
    if (part.is(node, W, "ins") || part.is(node, W, "moveTo")) && subtree_matches(part, node, ctx) {
        return Some(rewrite_element(part, node, ctx));
    }
    None
}

/// Whether `container` directly contains a paragraph whose mark deletion (on accept) or mark
/// insertion (on reject) matches `target_id`.
fn has_merging_paragraph_mark(
    part: &XmlPart,
    container: NodeKey,
    target_id: Option<&str>,
    accept: bool,
) -> bool {
    part.element_children(container)
        .any(|child| part.is(child, W, "p") && para_mark_dissolves(part, child, target_id, accept))
}

/// The local names of the marks that remove what they mark: deletions on accept, insertions
/// on reject.
const fn removing_marks(accept: bool) -> [&'static str; 2] {
    if accept {
        ["del", "moveFrom"]
    } else {
        ["ins", "moveTo"]
    }
}

/// Whether the element `holder` has a child that removes what it marks under the review and
/// matches `target_id`.
fn has_removing_mark(
    part: &XmlPart,
    holder: NodeKey,
    target_id: Option<&str>,
    accept: bool,
) -> bool {
    let locals = removing_marks(accept);
    part.element_children(holder).any(|mark| {
        locals.iter().any(|local| part.is(mark, W, local)) && matches_target(part, mark, target_id)
    })
}

fn para_mark_dissolves(
    part: &XmlPart,
    paragraph: NodeKey,
    target_id: Option<&str>,
    accept: bool,
) -> bool {
    w_child(part, paragraph, "pPr")
        .and_then(|ppr| w_child(part, ppr, "rPr"))
        .is_some_and(|rpr| has_removing_mark(part, rpr, target_id, accept))
}

fn row_is_removed(part: &XmlPart, row: NodeKey, target_id: Option<&str>, accept: bool) -> bool {
    w_child(part, row, "trPr").is_some_and(|trpr| has_removing_mark(part, trpr, target_id, accept))
}

fn table_is_removed(part: &XmlPart, tbl: NodeKey, target_id: Option<&str>, accept: bool) -> bool {
    let mut has_row = false;
    for child in part.element_children(tbl) {
        if part.is(child, W, "tr") {
            has_row = true;
            if !row_is_removed(part, child, target_id, accept) {
                return false;
            }
        }
    }
    has_row
}

fn is_pr_with_matching_change(part: &XmlPart, node: NodeKey, target_id: Option<&str>) -> bool {
    PR_CHANGES.iter().any(|&(change_local, parent_local)| {
        part.is(node, W, parent_local)
            && w_child(part, node, change_local)
                .is_some_and(|change| matches_target(part, change, target_id))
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
fn rewrite_block_container(part: &XmlPart, container: NodeKey, ctx: ReviewCtx<'_>) -> String {
    let (open_tag, close_tag) = tags(part, container);
    let w = part
        .name(container)
        .and_then(|name| name.prefix)
        .unwrap_or("w");
    let entries = build_block_entries(part, container, ctx);
    let is_cell = part.is(container, W, "tc");
    let out_parts = merge_block_entries(&entries, ctx.accept, is_cell, w);
    let mut out = open_tag;
    for piece in out_parts {
        out.push_str(&piece);
    }
    out.push_str(&close_tag);
    out
}

fn build_block_entries(part: &XmlPart, container: NodeKey, ctx: ReviewCtx<'_>) -> Vec<BlockEntry> {
    let mut entries = Vec::new();
    for child in part.element_children(container) {
        let is_p = part.is(child, W, "p");
        let is_tbl = !is_p && part.is(child, W, "tbl");
        if is_tbl && table_is_removed(part, child, ctx.target_id, ctx.accept) {
            continue;
        }
        let dissolves = is_p && para_mark_dissolves(part, child, ctx.target_id, ctx.accept);
        let xml = rewrite_element(part, child, ctx);
        let inner_without_ppr = if dissolves {
            rewrite_paragraph_content_only(part, child, ctx)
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
    entries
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
                (accept, is_cell),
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
    (accept, is_cell): (bool, bool),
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

/// Rewrites only the non-`pPr` children of `paragraph`.
fn rewrite_paragraph_content_only(
    part: &XmlPart,
    paragraph: NodeKey,
    ctx: ReviewCtx<'_>,
) -> String {
    let mut out = String::new();
    for child in part.element_children(paragraph) {
        if part.is(child, W, "pPr") {
            continue;
        }
        out.push_str(&rewrite_element(part, child, ctx));
    }
    out
}

/// The children of `node`, each element written by `rewrite` and every other node as written.
fn rewritten_children(
    part: &XmlPart,
    node: NodeKey,
    rewrite: &dyn Fn(NodeKey) -> String,
) -> String {
    let mut inner = String::new();
    for child in part.children(node) {
        if part.name(child).is_some() {
            inner.push_str(&rewrite(child));
        } else {
            inner.push_str(&markup(part, child));
        }
    }
    inner
}

/// Rewrites an arbitrary XML element, preserving untouched subtrees byte-for-byte.
fn rewrite_element(part: &XmlPart, node: NodeKey, ctx: ReviewCtx<'_>) -> String {
    if !subtree_matches(part, node, ctx) {
        return markup(part, node);
    }
    if is_dropped_comment_anchor(part, node, ctx) {
        return String::new();
    }
    if is_block_container(part, node)
        && has_merging_paragraph_mark(part, node, ctx.target_id, ctx.accept)
    {
        return rewrite_block_container(part, node, ctx);
    }
    if (part.is(node, W, "tr") && row_is_removed(part, node, ctx.target_id, ctx.accept))
        || (part.is(node, W, "tbl") && table_is_removed(part, node, ctx.target_id, ctx.accept))
    {
        return String::new();
    }
    if is_pr_with_matching_change(part, node, ctx.target_id) {
        return rewrite_pr_element(part, node, ctx);
    }
    if is_revision_element(part, node) && matches_target(part, node, ctx.target_id) {
        return rewrite_revision(part, node, ctx);
    }
    // Recurse into children while preserving exact surrounding tags.
    let (open_tag, close_tag) = tags(part, node);
    let inner = rewritten_children(part, node, &|child| rewrite_element(part, child, ctx));
    // If an enclosing wrapper became empty after removing revisions inside it, drop it.
    if ["ins", "moveTo", "fldSimple", "hyperlink"]
        .iter()
        .any(|local| part.is(node, W, local))
        && inner.trim().is_empty()
    {
        return String::new();
    }
    format!("{open_tag}{inner}{close_tag}")
}

/// Rewrites a `<w:*Pr>` element whose `<w:*PrChange>` child matches `ctx.target_id`.
fn rewrite_pr_element(part: &XmlPart, pr_node: NodeKey, ctx: ReviewCtx<'_>) -> String {
    let local = part.name(pr_node).map_or("pPr", |name| name.local);
    let change_local = PR_CHANGES
        .iter()
        .find(|&&(_, p)| p == local)
        .map_or("pPrChange", |&(c, _)| c);
    let (open_tag, close_tag) = tags(part, pr_node);

    if ctx.accept {
        let mut inner = String::new();
        for child in part.element_children(pr_node) {
            if part.is(child, W, change_local) && matches_target(part, child, ctx.target_id) {
                continue;
            }
            inner.push_str(&rewrite_element(part, child, ctx));
        }
        return format!("{open_tag}{inner}{close_tag}");
    }

    // Reject: restore the saved `<w:*Pr>` snapshot from inside `<w:*PrChange>`.
    let Some(change_node) = w_child(part, pr_node, change_local)
        .filter(|&change| matches_target(part, change, ctx.target_id))
    else {
        return markup(part, pr_node);
    };
    let saved_inner = w_child(part, change_node, local).map_or_default(|saved| {
        part.element_children(saved)
            .map(|child| markup(part, child))
            .collect::<String>()
    });
    if local == "pPr" {
        // CT_PPrChange/w:pPr holds CT_PPrBase only; preserve current rPr (rejected) and sectPr.
        let mut tail = String::new();
        for child in part.element_children(pr_node) {
            if part.is(child, W, "rPr") || part.is(child, W, "sectPr") {
                tail.push_str(&rewrite_element(part, child, ctx));
            }
        }
        return format!("{open_tag}{saved_inner}{tail}{close_tag}");
    }
    format!("{open_tag}{saved_inner}{close_tag}")
}

/// Rewrites a single matching tracked-change element under `ctx.accept` or reject.
fn rewrite_revision(part: &XmlPart, node: NodeKey, ctx: ReviewCtx<'_>) -> String {
    let local = local_name(part, node);
    if RANGE_MARKERS.contains(&local)
        || RECORD_ONLY.contains(&local)
        || PR_CHANGES.iter().any(|&(c, _)| c == local)
    {
        return String::new();
    }
    if crate::revisions::is_insertion_element(local) {
        // Accept an insertion by unwrapping it, with its children rewritten so that a nested
        // deletion goes too; reject it by removing it with all that it holds.
        return if ctx.accept {
            rewritten_children(part, node, &|child| rewrite_element(part, child, ctx))
        } else {
            String::new()
        };
    }
    if is_deletion_element(local) && !ctx.accept {
        // Reject deletion: unwrap and convert w:delText -> w:t, w:delInstrText -> w:instrText.
        return rewritten_children(part, node, &|child| unwrap_deleted_child(part, child, ctx));
    }
    String::new()
}

/// Rewrites a child inside a rejected `<w:del>` / `<w:moveFrom>`, converting `<w:delText>` to
/// `<w:t>` and `<w:delInstrText>` to `<w:instrText>` while preserving all other bytes.
fn unwrap_deleted_child(part: &XmlPart, node: NodeKey, ctx: ReviewCtx<'_>) -> String {
    if is_dropped_comment_anchor(part, node, ctx) {
        return String::new();
    }
    for (from, to) in [("delText", "t"), ("delInstrText", "instrText")] {
        if part.is(node, W, from) {
            let bytes = part.node_bytes(node);
            return rename_element_tags(&bytes, &(0..bytes.len()), from, to);
        }
    }
    if is_revision_element(part, node) && matches_target(part, node, ctx.target_id) {
        return rewrite_revision(
            part,
            node,
            ReviewCtx {
                accept: false,
                ..ctx
            },
        );
    }
    if part.element_children(node).next().is_none() {
        return markup(part, node);
    }
    let (open_tag, close_tag) = tags(part, node);
    let inner = rewritten_children(part, node, &|child| unwrap_deleted_child(part, child, ctx));
    format!("{open_tag}{inner}{close_tag}")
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
