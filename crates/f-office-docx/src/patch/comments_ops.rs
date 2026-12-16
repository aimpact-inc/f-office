//! Threaded comment operations: `w14:paraId` allocation, reply anchoring in `document.xml`,
//! cascading deletion, and `word/commentsExtended.xml` (`w15:commentsEx`) serialization, each
//! change of a part as read a rewrite of it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write as _;

use f_office_xml::{Document, NodeId, XmlPart, escaped};

use super::build::{prefix, run_text};
use super::tree::Tree;
use super::{Comment, PatchFault};
use crate::comments::CommentExEntry;
use crate::ns::{MC, W, W14, W15};
use crate::params::{HEX_RADIX, MAX_PARA_ID};
use crate::transaction::lower::rewrite::{AttributeName, Place, Rewrite, Side};
use crate::transaction::lower::tags::start_tag_end;

/// Extended comment entry queued for creation in `word/commentsExtended.xml`.
#[derive(Clone, Debug)]
pub(super) struct CommentExSpec {
    pub(super) edit: usize,
    pub(super) para_id: String,
    pub(super) parent_para_id: Option<String>,
    pub(super) resolved: bool,
}

/// Collects all existing 32-bit hex `w14:paraId` and `w15:paraId*` values across `main`,
/// `comments`, and `extended`.
pub(super) fn collect_used_para_ids(
    main: &Document,
    comments: Option<&Document>,
    extended: Option<&Document>,
) -> HashSet<u32> {
    let mut used = HashSet::new();
    scan_w14_para_ids(main, &mut used);
    if let Some(doc) = comments {
        scan_w14_para_ids(doc, &mut used);
    }
    if let Some(doc) = extended {
        scan_w15_para_ids(doc, &mut used);
    }
    used
}

fn scan_w14_para_ids(doc: &Document, used: &mut HashSet<u32>) {
    let mut stack: Vec<NodeId> = doc.root().into_iter().collect();
    while let Some(node) = stack.pop() {
        if let Some(raw) = doc.attribute(node, Some(W14), "paraId")
            && let Ok(val) = u32::from_str_radix(raw.trim(), HEX_RADIX)
        {
            used.insert(val);
        }
        stack.extend(doc.child_elements(node));
    }
}

fn scan_w15_para_ids(doc: &Document, used: &mut HashSet<u32>) {
    let Ok(root) = doc.root() else {
        return;
    };
    for node in doc.child_elements(root) {
        for attr in ["paraId", "paraIdParent"] {
            if let Some(raw) = doc.attribute(node, Some(W15), attr)
                && let Ok(val) = u32::from_str_radix(raw.trim(), HEX_RADIX)
            {
                used.insert(val);
            }
        }
    }
}

/// Allocates the next unused 8-digit uppercase hex `w14:paraId` strictly within
/// `0x0000_0001..=MAX_PARA_ID`.
pub(super) fn alloc_para_id(used: &mut HashSet<u32>, next: &mut u32) -> Result<String, PatchFault> {
    let mut candidate = (*next).max(1);
    while candidate <= MAX_PARA_ID {
        if used.insert(candidate) {
            *next = candidate.saturating_add(1);
            return Ok(format!("{candidate:08X}"));
        }
        if candidate == MAX_PARA_ID {
            break;
        }
        candidate += 1;
    }
    Err(PatchFault::NoFreeId("paraId"))
}

/// Finds the `<w:comment>` child of `root` whose `w:id` equals `id`.
pub(super) fn find_comment_node(doc: &Document, root: NodeId, id: &str) -> Option<NodeId> {
    doc.child_elements(root)
        .find(|&n| doc.is(n, W, "comment") && doc.attribute(n, Some(W), "id") == Some(id))
}

/// Returns the last `<w:p>` of `comment` and its existing `w14:paraId`, if any.
pub(super) fn last_para_of_comment(
    doc: &Document,
    comment: NodeId,
) -> Option<(NodeId, Option<String>)> {
    let para = doc
        .child_elements(comment)
        .filter(|&n| doc.is(n, W, "p"))
        .last()?;
    let para_id = doc.attribute(para, Some(W14), "paraId").map(str::to_owned);
    Some((para, para_id))
}

/// Whether `root` already binds prefix `w14` to the Word 2010 namespace and lists `w14` in
/// `mc:Ignorable`.
pub(super) fn root_has_w14_ignorable(doc: &Document, root: NodeId) -> bool {
    let binds_w14 = doc
        .namespaces_in_scope(root)
        .iter()
        .any(|(prefix, uri)| *prefix == "w14" && *uri == W14);
    let ignorable = doc
        .attribute(root, Some(MC), "Ignorable")
        .is_some_and(|list| list.split_whitespace().any(|tok| tok == "w14"));
    binds_w14 && ignorable
}

/// Renders one `<w:comment>` element carrying `w14:paraId="{para_id}"` on its `<w:p>`.
pub(super) fn comment_xml(
    w: &str,
    id: i64,
    comment: &Comment,
    para_id: &str,
    declare_w14: bool,
) -> String {
    let text = if comment.value.is_empty() {
        String::new()
    } else {
        format!("<{w}:r>{}</{w}:r>", run_text(w, &comment.value))
    };
    let mut attributes = format!(r#"{w}:id="{id}" {w}:author="{}""#, escaped(&comment.author));
    if let Some(date) = &comment.date {
        let _ = write!(attributes, r#" {w}:date="{}""#, escaped(date));
    }
    if let Some(initials) = &comment.initials {
        let _ = write!(attributes, r#" {w}:initials="{}""#, escaped(initials));
    }
    let w14_decl = if declare_w14 {
        format!(r#" xmlns:w14="{W14}" xmlns:mc="{MC}" mc:Ignorable="w14""#)
    } else {
        String::new()
    };
    format!(
        r#"<{w}:comment {attributes}><{w}:p{w14_decl} w14:paraId="{para_id}"><{w}:r><{w}:annotationRef/></{w}:r>{text}</{w}:p></{w}:comment>"#
    )
}

/// The rewrite of the operation `edit` that gives the paragraph `paragraph` of the editable part
/// `part` the attribute `w14:paraId="{para_id}"`: with `declare_w14`, the paragraph written
/// again with the declarations of `w14` and `mc` and `mc:Ignorable="w14"` before it, after
/// its last attribute.
pub(super) fn para_id_rewrite(
    part: &XmlPart,
    (edit, paragraph): (usize, NodeId),
    para_id: &str,
    declare_w14: bool,
) -> Option<Rewrite> {
    let key = part.key(paragraph);
    if !declare_w14 {
        let name = AttributeName {
            namespace: Some(W14.to_owned()),
            local: "paraId".to_owned(),
            written: "w14:paraId".to_owned(),
        };
        return Some(Rewrite::new(
            edit,
            Place::Attribute(key, name),
            para_id.to_owned(),
        ));
    }
    let bytes = part.original_bytes();
    let span = part.source_span(key)?;
    let tag_end = start_tag_end(bytes, span.start);
    // An empty-element tag ends in `/>`, a start tag in `>`.
    let at = if bytes.get(tag_end.saturating_sub(2)) == Some(&b'/') {
        tag_end.saturating_sub(2)
    } else {
        tag_end.saturating_sub(1)
    };
    let text = |range| String::from_utf8_lossy(bytes.get(range).unwrap_or_default()).into_owned();
    let xml = format!(
        r#"{} xmlns:w14="{W14}" xmlns:mc="{MC}" mc:Ignorable="w14" w14:paraId="{para_id}"{}"#,
        text(span.start..at),
        text(at..span.end)
    );
    Some(Rewrite::node(edit, key, xml))
}

/// Anchors a reply comment `reply_id` to `parent_id`'s existing comment range and reference run
/// inside `main` (`word/document.xml`), matching Word's threaded comment convention: each mark
/// right after the parent's.
pub(super) fn reply_anchor_rewrites(
    main: &Tree<'_>,
    edit: usize,
    parent_id: &str,
    reply_id: i64,
) -> Result<Vec<Rewrite>, PatchFault> {
    let Ok(root) = main.doc.root() else {
        return Ok(Vec::new());
    };
    let w = prefix(main.doc, root)?;
    let (start_node, end_node, ref_node) = find_parent_marks(main.doc, root, parent_id);
    let after = |node: NodeId, xml: String| {
        Rewrite::new(edit, Place::After(main.key(node)), xml).on(Side::After)
    };
    let mut rewrites = Vec::new();
    if let (Some(start), Some(end)) = (start_node, end_node) {
        rewrites.push(after(
            start,
            format!(r#"<{w}:commentRangeStart {w}:id="{reply_id}"/>"#),
        ));
        rewrites.push(after(
            end,
            format!(r#"<{w}:commentRangeEnd {w}:id="{reply_id}"/>"#),
        ));
        if let Some(ref_n) = ref_node {
            rewrites.push(after(
                ref_anchor(main, ref_n),
                format!(r#"<{w}:r><{w}:commentReference {w}:id="{reply_id}"/></{w}:r>"#),
            ));
        }
        return Ok(rewrites);
    }
    if let Some(ref_n) = ref_node {
        rewrites.push(after(
            ref_anchor(main, ref_n),
            format!(
                r#"<{w}:commentRangeStart {w}:id="{reply_id}"/><{w}:commentRangeEnd {w}:id="{reply_id}"/><{w}:r><{w}:commentReference {w}:id="{reply_id}"/></{w}:r>"#
            ),
        ));
    }
    Ok(rewrites)
}

/// The run of the comment reference `ref_node`, or the reference itself outside a run.
fn ref_anchor(main: &Tree<'_>, ref_node: NodeId) -> NodeId {
    main.parent(ref_node)
        .filter(|&p| main.doc.is(p, W, "r"))
        .unwrap_or(ref_node)
}

fn find_parent_marks(
    doc: &Document,
    root: NodeId,
    parent_id: &str,
) -> (Option<NodeId>, Option<NodeId>, Option<NodeId>) {
    let mut start = None;
    let mut end = None;
    let mut reference = None;
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if doc.attribute(node, Some(W), "id") == Some(parent_id) {
            if doc.is(node, W, "commentRangeStart") && start.is_none() {
                start = Some(node);
            } else if doc.is(node, W, "commentRangeEnd") && end.is_none() {
                end = Some(node);
            } else if doc.is(node, W, "commentReference") && reference.is_none() {
                reference = Some(node);
            }
        }
        let children: Vec<NodeId> = doc.child_elements(node).collect();
        stack.extend(children.into_iter().rev());
    }
    (start, end, reference)
}

/// Resolves the transitive set of comment IDs and `w14:paraId`s to delete starting at `root_id`
/// (cycle-safe BFS over `comments.xml` + `commentsExtended.xml`).
pub(super) fn cascade_comment_ids(
    comments_doc: &Document,
    comments_root: NodeId,
    extended: &HashMap<String, CommentExEntry>,
    root_id: &str,
) -> Result<(HashSet<String>, HashSet<String>), PatchFault> {
    let mut id_to_para: HashMap<String, Option<String>> = HashMap::new();
    let mut para_to_id: HashMap<String, String> = HashMap::new();
    for node in comments_doc
        .child_elements(comments_root)
        .filter(|&n| comments_doc.is(n, W, "comment"))
    {
        let Some(id) = comments_doc
            .attribute(node, Some(W), "id")
            .map(str::to_owned)
        else {
            continue;
        };
        let para_id = last_para_of_comment(comments_doc, node).and_then(|(_, pid)| pid);
        if let Some(ref pid) = para_id {
            para_to_id.insert(pid.clone(), id.clone());
        }
        id_to_para.insert(id, para_id);
    }
    if !id_to_para.contains_key(root_id) {
        return Err(PatchFault::NoComment(root_id.to_owned()));
    }
    let children_by_parent = build_children_map(extended, &para_to_id);
    let mut deleted_ids = HashSet::new();
    let mut deleted_paras = HashSet::new();
    let mut queue = VecDeque::from([root_id.to_owned()]);
    while let Some(id) = queue.pop_front() {
        if !deleted_ids.insert(id.clone()) {
            continue;
        }
        if let Some(Some(pid)) = id_to_para.get(&id) {
            deleted_paras.insert(pid.clone());
        }
        if let Some(kids) = children_by_parent.get(&id) {
            queue.extend(kids.iter().cloned());
        }
    }
    Ok((deleted_ids, deleted_paras))
}

fn build_children_map(
    extended: &HashMap<String, CommentExEntry>,
    para_to_id: &HashMap<String, String>,
) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for entry in extended.values() {
        let Some(parent_para) = &entry.parent_para_id else {
            continue;
        };
        if let (Some(parent_id), Some(child_id)) =
            (para_to_id.get(parent_para), para_to_id.get(&entry.para_id))
        {
            map.entry(parent_id.clone())
                .or_default()
                .push(child_id.clone());
        }
    }
    map
}

/// Builds the removals of all `commentRangeStart`, `commentRangeEnd`, and `commentReference`
/// marks in `main` whose `w:id` is in `target_ids`: a reference with its run when the run holds
/// only deleted references.
pub(super) fn delete_main_rewrites(
    main: &Tree<'_>,
    edit: usize,
    target_ids: &HashSet<String>,
) -> Vec<Rewrite> {
    let Ok(root) = main.doc.root() else {
        return Vec::new();
    };
    let mut rewrites = Vec::new();
    let mut removed: HashSet<NodeId> = HashSet::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if let Some(gone) = deleted_mark(main, node, target_ids) {
            if removed.insert(gone) {
                rewrites.push(Rewrite::node(edit, main.key(gone), String::new()));
            }
            continue;
        }
        stack.extend(main.doc.child_elements(node));
    }
    rewrites
}

/// The node that goes for the mark `node` of a deleted comment: the run of a reference that
/// holds only deleted references, else the mark; none for another node.
fn deleted_mark(main: &Tree<'_>, node: NodeId, target_ids: &HashSet<String>) -> Option<NodeId> {
    let doc = main.doc;
    let is_range = doc.is(node, W, "commentRangeStart") || doc.is(node, W, "commentRangeEnd");
    let is_ref = doc.is(node, W, "commentReference");
    if !is_range && !is_ref {
        return None;
    }
    let id = doc.attribute(node, Some(W), "id")?;
    if !target_ids.contains(id) {
        return None;
    }
    if is_ref
        && let Some(run) = main.parent(node).filter(|&p| doc.is(p, W, "r"))
        && run_only_deleted_refs(doc, run, target_ids)
    {
        return Some(run);
    }
    Some(node)
}

fn run_only_deleted_refs(doc: &Document, run: NodeId, target_ids: &HashSet<String>) -> bool {
    doc.child_elements(run).all(|child| {
        doc.is(child, W, "rPr")
            || (doc.is(child, W, "commentReference")
                && doc
                    .attribute(child, Some(W), "id")
                    .is_some_and(|id| target_ids.contains(id)))
    })
}

/// Builds the removals of the `<w:comment>` elements of the comments part `part` whose `w:id`
/// is in `target_ids`.
pub(super) fn delete_comments_rewrites(
    part: &XmlPart,
    comments_root: NodeId,
    edit: usize,
    target_ids: &HashSet<String>,
) -> Vec<Rewrite> {
    let comments_doc = part.original();
    comments_doc
        .child_elements(comments_root)
        .filter(|&n| {
            comments_doc.is(n, W, "comment")
                && comments_doc
                    .attribute(n, Some(W), "id")
                    .is_some_and(|id| target_ids.contains(id))
        })
        .map(|n| Rewrite::node(edit, part.key(n), String::new()))
        .collect()
}

/// Renders one `<w15:commentEx .../>` element using prefix `w15`.
pub(super) fn comment_ex_xml(w15: &str, spec: &CommentExSpec) -> String {
    let done = if spec.resolved { "1" } else { "0" };
    let parent = spec
        .parent_para_id
        .as_deref()
        .map_or_default(|p| format!(r#" {w15}:paraIdParent="{}""#, escaped(p)));
    format!(
        r#"<{w15}:commentEx {w15}:paraId="{}"{parent} {w15}:done="{done}"/>"#,
        escaped(&spec.para_id)
    )
}

/// Replaces an existing `<w15:commentEx .../>` element with updated `w15:done="1"|"0"`,
/// preserving `w15:paraId` and `w15:paraIdParent`.
pub(super) fn rewrite_comment_ex_done(
    doc: &Document,
    node: NodeId,
    w15: &str,
    para_id: &str,
    resolved: bool,
) -> String {
    let parent_para_id = doc
        .attribute(node, Some(W15), "paraIdParent")
        .map(str::to_owned);
    let spec = CommentExSpec {
        edit: 0,
        para_id: para_id.to_owned(),
        parent_para_id,
        resolved,
    };
    comment_ex_xml(w15, &spec)
}
