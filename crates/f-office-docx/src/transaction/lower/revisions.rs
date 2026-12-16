//! The markup of the tracked changes that an edit writes: a paragraph, a row, a table or the
//! runs of a cell marked as inserted or deleted, the runs of a paragraph wrapped in insertions,
//! the text of runs marked deleted, and the properties before a change of a paragraph's or a
//! run's properties. Each reads a markup tree, the current version of an editable XML part or a
//! fragment of new XML, so that the edits of `foffice` and of the editor write the same markup.

use std::fmt::Write as _;

use f_office_xml::escaped;

use super::tags::{open_and_close_tags, rename_element_tags};
use crate::ns::W;
use crate::params::MAX_TRACK_CHANGES_DEPTH as MAX_TRACK_DEPTH;
use crate::source_tree::MarkupTree;

pub(crate) mod text;

/// The author and the date that a new tracked change carries (**revision stamp**).
#[derive(Clone, Copy, Debug)]
pub(crate) struct RevisionStamp<'a> {
    /// The author, on `w:author`.
    pub(crate) author: &'a str,
    /// The date, on `w:date`, when there is one.
    pub(crate) date: Option<&'a str>,
}

/// Why the markup of a tracked change could not be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackFault {
    /// The changes nest deeper than the limit.
    Depth {
        /// The limit.
        limit: usize,
    },
    /// The element that the change marks has no prefix for its new elements.
    NoPrefix,
    /// A range of text that a tracked edit changes stands outside a run.
    NotInRun,
}

/// The source of the `w:id` of each new tracked change.
pub(crate) type NextId<'n, E> = dyn FnMut() -> Result<u64, E> + 'n;

/// The fault of a change nested deeper than the limit, when `depth` is past it.
fn check_depth(depth: usize) -> Result<(), TrackFault> {
    if depth > MAX_TRACK_DEPTH {
        return Err(TrackFault::Depth {
            limit: MAX_TRACK_DEPTH,
        });
    }
    Ok(())
}

/// The `w:id`, `w:author` and, when there is one, `w:date` attributes of a tracked change.
pub(crate) fn track_attrs(w: &str, id: u64, stamp: RevisionStamp<'_>) -> String {
    let mut attrs = format!(r#"{w}:id="{id}" {w}:author="{}""#, escaped(stamp.author));
    if let Some(date) = stamp.date {
        let _ = write!(attrs, r#" {w}:date="{}""#, escaped(date));
    }
    attrs
}

/// A `w:t` or `w:delText` element of `text`, which keeps its white space at its ends and its
/// tabs.
pub(crate) fn text_tag(w: &str, tag: &str, text: &str) -> String {
    if text.is_empty() {
        return format!("<{w}:{tag}/>");
    }
    let space = if text.starts_with(char::is_whitespace)
        || text.ends_with(char::is_whitespace)
        || text.contains('\t')
    {
        r#" xml:space="preserve""#
    } else {
        ""
    };
    format!("<{w}:{tag}{space}>{}</{w}:{tag}>", escaped(text))
}

/// The prefix of the WordprocessingML element `node`, which the new elements next to it or in
/// it take.
pub(crate) fn prefix<T: MarkupTree>(tree: &T, node: T::Node) -> Result<String, TrackFault> {
    tree.prefix(node)
        .map(str::to_owned)
        .ok_or(TrackFault::NoPrefix)
}

/// The first child element `w:local` of `node`.
fn child<T: MarkupTree>(tree: &T, node: T::Node, local: &str) -> Option<T::Node> {
    tree.element_children(node)
        .find(|&child| tree.is(child, W, local))
}

/// The start tag and the end tag of the element `node` as written; for an element written as
/// one empty tag, that tag as a start tag and an end tag of its name, or of `w:local`.
fn tags<T: MarkupTree>(tree: &T, node: T::Node, w: &str, local: &str) -> (String, String) {
    let markup = tree.markup(node);
    open_and_close_tags(markup.as_bytes(), &(0..markup.len()), w, local)
}

/// The element `node` with the local name of its tags changed from `from` to `to`.
fn renamed<T: MarkupTree>(tree: &T, node: T::Node, from: &str, to: &str) -> String {
    let markup = tree.markup(node);
    rename_element_tags(markup.as_bytes(), &(0..markup.len()), from, to)
}

/// The markup of the children of `node` as written, without the child elements for which
/// `skip` holds.
fn kept_children<T: MarkupTree>(tree: &T, node: T::Node, skip: &dyn Fn(T::Node) -> bool) -> String {
    tree.child_nodes(node)
        .into_iter()
        .filter(|&child| tree.local_name(child).is_none() || !skip(child))
        .map(|child| tree.markup(child).into_owned())
        .collect()
}

/// The children of the properties `target`, a `w:pPr` when `is_ppr` holds and else a `w:rPr`,
/// as the change of the properties keeps them: without the children that its schema leaves
/// out.
pub(crate) fn original_props<T: MarkupTree>(tree: &T, target: T::Node, is_ppr: bool) -> String {
    if is_ppr {
        // CT_PPrChange/w:pPr takes CT_PPrBase (no rPr, sectPr, or nested pPrChange).
        kept_children(tree, target, &|child| {
            ["rPr", "sectPr", "pPrChange"]
                .iter()
                .any(|local| tree.is(child, W, local))
        })
    } else {
        // CT_RPrChange/w:rPr takes CT_RPrOriginal (no nested rPrChange).
        kept_children(tree, target, &|child| tree.is(child, W, "rPrChange"))
    }
}

/// The added paragraph `para` with its paragraph mark marked inserted (`w:pPr/w:rPr/w:ins`) and
/// its content besides its `w:pPr` wrapped in insertions.
pub(crate) fn mark_inserted_paragraph<T: MarkupTree, E: From<TrackFault>>(
    tree: &T,
    para: T::Node,
    stamp: RevisionStamp<'_>,
    next_id: &mut NextId<'_, E>,
    depth: usize,
) -> Result<String, E> {
    check_depth(depth)?;
    let w = prefix(tree, para)?;
    let mark_id = next_id()?;
    let mark_xml = format!("<{w}:ins {}/>", track_attrs(&w, mark_id, stamp));
    let (open_tag, close_tag) = tags(tree, para, &w, "p");
    let ppr_xml = match child(tree, para, "pPr") {
        Some(ppr) => inject_para_rpr_mark(tree, ppr, &w, "ins", &mark_xml),
        None => format!("<{w}:pPr><{w}:rPr>{mark_xml}</{w}:rPr></{w}:pPr>"),
    };
    let children: Vec<T::Node> = tree
        .element_children(para)
        .filter(|&child| !tree.is(child, W, "pPr"))
        .collect();
    let wrapped_content = wrap_inserted_children(tree, &children, &w, stamp, next_id, depth + 1)?;
    Ok(format!("{open_tag}{ppr_xml}{wrapped_content}{close_tag}"))
}

/// The run content that Word reads as nothing when it stands in a paragraph without a run: a tab.
/// A change mark leaves it where it stands, since a mark holds no run content outside a run.
const UNREAD_WITHOUT_RUN: [&str; 1] = ["tab"];

/// Whether `node` is a break that stands in its paragraph without a run, which Word reads as a
/// run of its own without properties.
fn is_break_without_run<T: MarkupTree>(tree: &T, node: T::Node) -> bool {
    tree.is(node, W, "br")
}

/// The break `node`, which stands without a run, in a run of its own without properties.
fn break_in_run<T: MarkupTree>(tree: &T, node: T::Node, w: &str) -> String {
    let content = tree.markup(node);
    format!("<{w}:r>{content}</{w}:r>")
}

/// The inline children `children` of a paragraph wrapped in `w:ins`, with `w:fldSimple` and
/// `w:hyperlink` kept at the paragraph's level (ECMA-376 `CT_RunTrackChange` takes neither) and
/// their content wrapped instead. A break that stands without a run goes into the insertion in
/// a run of its own, and a tab that stands without a run, which Word reads as nothing, stays
/// outside it.
pub(crate) fn wrap_inserted_children<T: MarkupTree, E: From<TrackFault>>(
    tree: &T,
    children: &[T::Node],
    w: &str,
    stamp: RevisionStamp<'_>,
    next_id: &mut NextId<'_, E>,
    depth: usize,
) -> Result<String, E> {
    check_depth(depth)?;
    let mut out = String::new();
    let mut run_buf = String::new();
    let flush =
        |buf: &mut String, out: &mut String, next_id: &mut NextId<'_, E>| -> Result<(), E> {
            if !buf.trim().is_empty() {
                let id = next_id()?;
                let attrs = track_attrs(w, id, stamp);
                let _ = write!(out, "<{w}:ins {attrs}>{buf}</{w}:ins>");
            }
            buf.clear();
            Ok(())
        };
    for &child in children {
        if tree.is(child, W, "fldSimple") || tree.is(child, W, "hyperlink") {
            flush(&mut run_buf, &mut out, next_id)?;
            let local = tree.local_name(child).unwrap_or("fldSimple");
            let (open, close) = tags(tree, child, w, local);
            let inner_children: Vec<T::Node> = tree.element_children(child).collect();
            let wrapped_inner =
                wrap_inserted_children(tree, &inner_children, w, stamp, next_id, depth + 1)?;
            let _ = write!(out, "{open}{wrapped_inner}{close}");
        } else if is_break_without_run(tree, child) {
            run_buf.push_str(&break_in_run(tree, child, w));
        } else if UNREAD_WITHOUT_RUN
            .iter()
            .any(|local| tree.is(child, W, local))
        {
            flush(&mut run_buf, &mut out, next_id)?;
            out.push_str(&tree.markup(child));
        } else {
            run_buf.push_str(&tree.markup(child));
        }
    }
    flush(&mut run_buf, &mut out, next_id)?;
    Ok(out)
}

/// The row `row` marked inserted (`kind` `"ins"`) or deleted (`"del"`) in its `w:trPr`, with
/// each of its cells changed to match.
pub(crate) fn mark_tracked_row<T: MarkupTree, E: From<TrackFault>>(
    tree: &T,
    row: T::Node,
    kind: &str,
    stamp: RevisionStamp<'_>,
    next_id: &mut NextId<'_, E>,
    depth: usize,
) -> Result<String, E> {
    check_depth(depth)?;
    let w = prefix(tree, row)?;
    let mark_id = next_id()?;
    let mark_xml = format!("<{w}:{kind} {}/>", track_attrs(&w, mark_id, stamp));
    let (open_tag, close_tag) = tags(tree, row, &w, "tr");
    let mut out = open_tag;
    let has_trpr = child(tree, row, "trPr").is_some();
    let mut emitted_trpr = false;
    for child in tree.element_children(row) {
        if tree.is(child, W, "tblPrEx") {
            out.push_str(&tree.markup(child));
        } else if tree.is(child, W, "trPr") {
            out.push_str(&inject_ordered_child(
                tree,
                child,
                (&w, "trPr"),
                (kind, &mark_xml),
                &|c| tree.is(c, W, "trPrChange") || (kind == "ins" && tree.is(c, W, "del")),
            ));
            emitted_trpr = true;
        } else {
            if !has_trpr && !emitted_trpr {
                let _ = write!(out, "<{w}:trPr>{mark_xml}</{w}:trPr>");
                emitted_trpr = true;
            }
            out.push_str(&row_child(tree, child, (&w, kind), stamp, next_id, depth)?);
        }
    }
    if !has_trpr && !emitted_trpr {
        let _ = write!(out, "<{w}:trPr>{mark_xml}</{w}:trPr>");
    }
    out.push_str(&close_tag);
    Ok(out)
}

/// The child `child` of a row marked inserted or deleted (`kind`): a cell with its runs
/// wrapped in insertions or its content marked deleted, and another child as written.
fn row_child<T: MarkupTree, E: From<TrackFault>>(
    tree: &T,
    child: T::Node,
    (w, kind): (&str, &str),
    stamp: RevisionStamp<'_>,
    next_id: &mut NextId<'_, E>,
    depth: usize,
) -> Result<String, E> {
    if !tree.is(child, W, "tc") {
        return Ok(tree.markup(child).into_owned());
    }
    if kind == "ins" {
        wrap_cell_runs_inserted(tree, child, stamp, next_id, depth + 1)
    } else {
        mark_deleted_cell(tree, child, w, stamp, next_id, depth + 1)
    }
}

/// The cell `cell` with the runs of each of its paragraphs wrapped in `w:ins`.
fn wrap_cell_runs_inserted<T: MarkupTree, E: From<TrackFault>>(
    tree: &T,
    cell: T::Node,
    stamp: RevisionStamp<'_>,
    next_id: &mut NextId<'_, E>,
    depth: usize,
) -> Result<String, E> {
    check_depth(depth)?;
    let w = prefix(tree, cell)?;
    let (open_tag, close_tag) = tags(tree, cell, &w, "tc");
    let mut out = open_tag;
    for child in tree.element_children(cell) {
        if !tree.is(child, W, "p") {
            out.push_str(&tree.markup(child));
            continue;
        }
        let (p_open, p_close) = tags(tree, child, &w, "p");
        out.push_str(&p_open);
        let mut inline_children = Vec::new();
        for p_child in tree.element_children(child) {
            if tree.is(p_child, W, "pPr") {
                out.push_str(&tree.markup(p_child));
            } else {
                inline_children.push(p_child);
            }
        }
        out.push_str(&wrap_inserted_children(
            tree,
            &inline_children,
            &w,
            stamp,
            next_id,
            depth + 1,
        )?);
        out.push_str(&p_close);
    }
    out.push_str(&close_tag);
    Ok(out)
}

/// The paragraph `para` marked deleted: its paragraph mark marked deleted in
/// `w:pPr/w:rPr/w:del`, and its runs in deletions with their text as `w:delText`.
pub(crate) fn mark_deleted_paragraph<T: MarkupTree, E: From<TrackFault>>(
    tree: &T,
    para: T::Node,
    stamp: RevisionStamp<'_>,
    next_id: &mut NextId<'_, E>,
    depth: usize,
) -> Result<String, E> {
    check_depth(depth)?;
    let w = prefix(tree, para)?;
    let mark_id = next_id()?;
    let mark_xml = format!("<{w}:del {}/>", track_attrs(&w, mark_id, stamp));
    let (open_tag, close_tag) = tags(tree, para, &w, "p");
    let ppr_xml = match child(tree, para, "pPr") {
        Some(ppr) => inject_para_rpr_mark(tree, ppr, &w, "del", &mark_xml),
        None => format!("<{w}:pPr><{w}:rPr>{mark_xml}</{w}:rPr></{w}:pPr>"),
    };
    let mut out = format!("{open_tag}{ppr_xml}");
    for child in tree.element_children(para) {
        if tree.is(child, W, "pPr") {
            continue;
        }
        out.push_str(&mark_deleted_content(
            tree,
            child,
            &w,
            stamp,
            next_id,
            depth + 1,
        )?);
    }
    out.push_str(&close_tag);
    Ok(out)
}

/// The cell `cell` of a deleted row with the content of each of its paragraphs marked deleted.
fn mark_deleted_cell<T: MarkupTree, E: From<TrackFault>>(
    tree: &T,
    cell: T::Node,
    w: &str,
    stamp: RevisionStamp<'_>,
    next_id: &mut NextId<'_, E>,
    depth: usize,
) -> Result<String, E> {
    check_depth(depth)?;
    let (open_tag, close_tag) = tags(tree, cell, w, "tc");
    let mut out = open_tag;
    for child in tree.element_children(cell) {
        if !tree.is(child, W, "p") {
            out.push_str(&tree.markup(child));
            continue;
        }
        let (p_open, p_close) = tags(tree, child, w, "p");
        out.push_str(&p_open);
        for p_child in tree.element_children(child) {
            if tree.is(p_child, W, "pPr") {
                out.push_str(&tree.markup(p_child));
            } else {
                out.push_str(&mark_deleted_content(
                    tree,
                    p_child,
                    w,
                    stamp,
                    next_id,
                    depth + 1,
                )?);
            }
        }
        out.push_str(&p_close);
    }
    out.push_str(&close_tag);
    Ok(out)
}

/// The containers of runs that a deletion keeps and marks inside: a deletion does not wrap them.
const DELETED_CONTAINERS: [&str; 6] = [
    "hyperlink",
    "sdt",
    "sdtContent",
    "smartTag",
    "fldSimple",
    "customXml",
];

/// A run or a container of runs of a deleted paragraph or cell, marked deleted: a run in a
/// deletion, a break that stands without a run in a deletion of a run of its own, an insertion
/// of the same author gone and one of another author kept with its content marked deleted.
fn mark_deleted_content<T: MarkupTree, E: From<TrackFault>>(
    tree: &T,
    node: T::Node,
    w: &str,
    stamp: RevisionStamp<'_>,
    next_id: &mut NextId<'_, E>,
    depth: usize,
) -> Result<String, E> {
    check_depth(depth)?;
    if tree.is(node, W, "del") || tree.is(node, W, "moveFrom") {
        return Ok(tree.markup(node).into_owned());
    }
    if tree.is(node, W, "ins") || tree.is(node, W, "moveTo") {
        return mark_deleted_insertion(tree, node, w, stamp, next_id, depth);
    }
    if tree.is(node, W, "r") {
        let id = next_id()?;
        let attrs = track_attrs(w, id, stamp);
        let converted = convert_run_to_deleted(tree, node, w);
        return Ok(format!("<{w}:del {attrs}>{converted}</{w}:del>"));
    }
    if is_break_without_run(tree, node) {
        let id = next_id()?;
        let attrs = track_attrs(w, id, stamp);
        let run = break_in_run(tree, node, w);
        return Ok(format!("<{w}:del {attrs}>{run}</{w}:del>"));
    }
    if DELETED_CONTAINERS
        .iter()
        .any(|local| tree.is(node, W, local))
    {
        return mark_deleted_container(tree, node, w, stamp, next_id, depth);
    }
    Ok(tree.markup(node).into_owned())
}

/// The insertion `node` (`w:ins` or `w:moveTo`) of a deleted paragraph or cell: gone when its
/// author is the stamp's, and else kept with its content marked deleted, or gone when nothing
/// stays in it.
fn mark_deleted_insertion<T: MarkupTree, E: From<TrackFault>>(
    tree: &T,
    node: T::Node,
    w: &str,
    stamp: RevisionStamp<'_>,
    next_id: &mut NextId<'_, E>,
    depth: usize,
) -> Result<String, E> {
    let author = tree.attribute(node, Some(W), "author").unwrap_or("");
    if author == stamp.author {
        return Ok(String::new());
    }
    let local = tree.local_name(node).unwrap_or("ins");
    let (open_tag, close_tag) = tags(tree, node, w, local);
    let mut inner = String::new();
    for child in tree.element_children(node) {
        inner.push_str(&mark_deleted_content(
            tree,
            child,
            w,
            stamp,
            next_id,
            depth + 1,
        )?);
    }
    if inner.trim().is_empty() {
        return Ok(String::new());
    }
    Ok(format!("{open_tag}{inner}{close_tag}"))
}

/// The container of runs `node` of a deleted paragraph or cell, with its content marked
/// deleted and the properties of a content control as written.
fn mark_deleted_container<T: MarkupTree, E: From<TrackFault>>(
    tree: &T,
    node: T::Node,
    w: &str,
    stamp: RevisionStamp<'_>,
    next_id: &mut NextId<'_, E>,
    depth: usize,
) -> Result<String, E> {
    let local = tree.local_name(node).unwrap_or("hyperlink");
    let (open_tag, close_tag) = tags(tree, node, w, local);
    let mut inner = String::new();
    for child in tree.element_children(node) {
        if tree.is(child, W, "sdtPr") || tree.is(child, W, "sdtEndPr") {
            inner.push_str(&tree.markup(child));
        } else {
            inner.push_str(&mark_deleted_content(
                tree,
                child,
                w,
                stamp,
                next_id,
                depth + 1,
            )?);
        }
    }
    Ok(format!("{open_tag}{inner}{close_tag}"))
}

/// The run `run` with its `w:t` written as `w:delText` and its `w:instrText` as
/// `w:delInstrText`, and its attributes and other children as written.
fn convert_run_to_deleted<T: MarkupTree>(tree: &T, run: T::Node, w: &str) -> String {
    let (open_tag, close_tag) = tags(tree, run, w, "r");
    let mut inner = String::new();
    for child in tree.element_children(run) {
        if tree.is(child, W, "t") {
            inner.push_str(&renamed(tree, child, "t", "delText"));
        } else if tree.is(child, W, "instrText") {
            inner.push_str(&renamed(tree, child, "instrText", "delInstrText"));
        } else {
            inner.push_str(&tree.markup(child));
        }
    }
    format!("{open_tag}{inner}{close_tag}")
}

/// The paragraph properties `ppr` with the mark `mark_xml` of the paragraph mark (`kind`
/// `"ins"` or `"del"`) in their `w:rPr`, in the order of ECMA-376 `CT_PPr` and `CT_ParaRPr`.
fn inject_para_rpr_mark<T: MarkupTree>(
    tree: &T,
    ppr: T::Node,
    w: &str,
    kind: &str,
    mark_xml: &str,
) -> String {
    let (open_tag, close_tag) = tags(tree, ppr, w, "pPr");
    let mut out = open_tag;
    let has_rpr = child(tree, ppr, "rPr").is_some();
    let mut emitted_rpr = false;
    for child in tree.element_children(ppr) {
        if tree.is(child, W, "rPr") {
            out.push_str(&inject_ordered_child(
                tree,
                child,
                (w, "rPr"),
                (kind, mark_xml),
                &|c| !(kind == "del" && tree.is(c, W, "ins")),
            ));
            emitted_rpr = true;
        } else if (tree.is(child, W, "sectPr") || tree.is(child, W, "pPrChange"))
            && !has_rpr
            && !emitted_rpr
        {
            let _ = write!(out, "<{w}:rPr>{mark_xml}</{w}:rPr>");
            emitted_rpr = true;
            out.push_str(&tree.markup(child));
        } else {
            out.push_str(&tree.markup(child));
        }
    }
    if !has_rpr && !emitted_rpr {
        let _ = write!(out, "<{w}:rPr>{mark_xml}</{w}:rPr>");
    }
    out.push_str(&close_tag);
    out
}

/// The element `parent` with the mark `mark_xml` in place of its child `w:kind`, or before its
/// first child for which `insert_before` holds, or last, and its other children as written.
fn inject_ordered_child<T: MarkupTree>(
    tree: &T,
    parent: T::Node,
    (w, local): (&str, &str),
    (kind, mark_xml): (&str, &str),
    insert_before: &dyn Fn(T::Node) -> bool,
) -> String {
    let (open_tag, close_tag) = tags(tree, parent, w, local);
    let mut out = open_tag;
    let mut inserted = false;
    for child in tree.element_children(parent) {
        if tree.is(child, W, kind) {
            out.push_str(mark_xml);
            inserted = true;
            continue;
        }
        if !inserted && insert_before(child) {
            out.push_str(mark_xml);
            inserted = true;
        }
        out.push_str(&tree.markup(child));
    }
    if !inserted {
        out.push_str(mark_xml);
    }
    out.push_str(&close_tag);
    out
}

/// The table `tbl` with each of its rows marked inserted (`kind` `"ins"`) or deleted
/// (`"del"`), and its `w:tblPr` and `w:tblGrid` as written.
pub(crate) fn mark_tracked_table<T: MarkupTree, E: From<TrackFault>>(
    tree: &T,
    tbl: T::Node,
    kind: &str,
    stamp: RevisionStamp<'_>,
    next_id: &mut NextId<'_, E>,
    depth: usize,
) -> Result<String, E> {
    check_depth(depth)?;
    let w = prefix(tree, tbl)?;
    let (open_tag, close_tag) = tags(tree, tbl, &w, "tbl");
    let mut out = open_tag;
    for child in tree.element_children(tbl) {
        if tree.is(child, W, "tr") {
            out.push_str(&mark_tracked_row(
                tree,
                child,
                kind,
                stamp,
                next_id,
                depth + 1,
            )?);
        } else {
            out.push_str(&tree.markup(child));
        }
    }
    out.push_str(&close_tag);
    Ok(out)
}

#[cfg(test)]
mod tests;
