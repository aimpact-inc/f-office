//! Tracked-change authoring for patch operations: revision-aware text splices (including
//! same-author in-place edits and cross-author nested deletions/sibling insertions), tracked
//! paragraph and table-row additions and removals, and property-change history records
//! (`w:pPrChange`, `w:rPrChange`).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::ops::Range;

use f_office_xml::{Document, Limits as XmlLimits, NodeId, NodeKind, escaped};

use super::build::{
    self, check_fragment, copy_children, end_tag_start, prefix, start_tag_end, wrap_empty,
};
use super::node;
use super::path::Selected;
use super::text::{Placed, TextCut, Walk, place_cuts, walk};
use super::tree::Tree;
use super::{NodeShape, PatchError, PatchFault, Position, ShapeFault, Side, Splice, TrackChanges};
use crate::ns::W;
use crate::params::MAX_TRACK_CHANGES_DEPTH as MAX_TRACK_DEPTH;

/// A top-level XML unit spliced when applying tracked text cuts in a paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    /// A plain run outside any insertion wrapper.
    Run(NodeId),
    /// An insertion wrapper (`w:ins` or `w:moveTo`) whose children include touched runs.
    Ins(NodeId),
}

/// One emitted fragment produced while splitting a touched run.
enum RunSegment {
    /// Unchanged run XML preserved verbatim in its original wrapper context.
    Keep(String),
    /// Deleted text with its source run properties (`w:rPr` bytes, empty when absent).
    Delete { rpr: String, text: String },
    /// Inserted text with its target run properties (`w:rPr` bytes, empty when absent).
    Insert { rpr: String, text: String },
}

/// Formats `w:id`, `w:author`, and optional `w:date` attributes for a tracked-change element.
pub(super) fn track_attrs(w: &str, id: i64, track: &TrackChanges) -> String {
    let mut attrs = format!(r#"{w}:id="{id}" {w}:author="{}""#, escaped(&track.author));
    if let Some(date) = &track.date {
        let _ = write!(attrs, r#" {w}:date="{}""#, escaped(date));
    }
    attrs
}

/// Builds a `<w:t>` or `<w:delText>` element preserving leading/trailing whitespace and tabs.
pub(super) fn text_tag(w: &str, tag: &str, text: &str) -> String {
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

struct TouchedText {
    units: BTreeMap<usize, (Unit, usize)>,
    touched_by_piece: BTreeMap<usize, Vec<usize>>,
    pieces_by_run: BTreeMap<usize, Vec<usize>>,
}

struct TextRewriteCtx<'a> {
    main: &'a Tree<'a>,
    w: &'a str,
    walk: &'a Walk,
    placed: &'a [Placed<'a>],
    touched_by_piece: &'a BTreeMap<usize, Vec<usize>>,
    pieces_by_run: &'a BTreeMap<usize, Vec<usize>>,
}

/// Plans tracked-change splices for text-range operations `cuts` in `paragraph`.
pub(super) fn tracked_text_splices(
    main: &Tree<'_>,
    paragraph: NodeId,
    cuts: &[TextCut<'_>],
    track: &TrackChanges,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
) -> Result<Vec<Splice>, PatchError> {
    let doc = main.doc;
    let walk = walk(main, paragraph);
    let placed = place_cuts(&walk, doc, cuts)?;
    let first_edit = cuts.first().map_or(0, |cut| cut.edit);
    let w = prefix(doc, paragraph).map_err(super::at_edit(first_edit))?;
    let touched = collect_touched_units(main, &walk, &placed)?;
    let ctx = TextRewriteCtx {
        main,
        w: &w,
        walk: &walk,
        placed: &placed,
        touched_by_piece: &touched.touched_by_piece,
        pieces_by_run: &touched.pieces_by_run,
    };

    let mut splices = Vec::new();
    for (_, (unit, edit)) in touched.units {
        match unit {
            Unit::Run(run) => {
                let segments = expand_run(&ctx, run);
                let out = render_plain_run_segments(&w, segments, track, next_id)
                    .map_err(super::at_edit(edit))?;
                check_fragment(main, run, &out).map_err(super::at_edit(edit))?;
                splices.push(Splice::new(edit, main.span(run), out));
            }
            Unit::Ins(ins_node) => {
                let out =
                    rewrite_ins(&ctx, ins_node, track, next_id).map_err(super::at_edit(edit))?;
                if !out.is_empty() {
                    check_fragment(main, ins_node, &out).map_err(super::at_edit(edit))?;
                }
                splices.push(Splice::new(edit, main.span(ins_node), out));
            }
        }
    }
    Ok(splices)
}

fn collect_touched_units(
    main: &Tree<'_>,
    walk: &Walk,
    placed: &[Placed<'_>],
) -> Result<TouchedText, PatchError> {
    let mut units: BTreeMap<usize, (Unit, usize)> = BTreeMap::new();
    let mut touched_by_piece: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (cut_idx, cut) in placed.iter().enumerate() {
        for (piece_idx, piece) in walk.pieces.iter().enumerate() {
            let end = piece.start + piece.elem.text.len();
            let hit = cut.last_piece == piece_idx
                || (!cut.range.is_empty() && piece.start < cut.range.end && cut.range.start < end);
            if !hit {
                continue;
            }
            touched_by_piece.entry(piece_idx).or_default().push(cut_idx);
            let unit = piece_unit(piece).ok_or(PatchError {
                edit: Some(cut.edit),
                fault: PatchFault::WrongKind {
                    needs: "a range of text in runs",
                },
            })?;
            let node = match unit {
                Unit::Run(n) | Unit::Ins(n) => n,
            };
            units
                .entry(main.span(node).start)
                .and_modify(|(_, e)| *e = (*e).min(cut.edit))
                .or_insert((unit, cut.edit));
        }
    }
    let mut pieces_by_run: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &piece_idx in touched_by_piece.keys() {
        if let Some(run) = walk.pieces.get(piece_idx).and_then(|p| p.run) {
            pieces_by_run
                .entry(main.span(run).start)
                .or_default()
                .push(piece_idx);
        }
    }
    Ok(TouchedText {
        units,
        touched_by_piece,
        pieces_by_run,
    })
}

fn piece_unit(piece: &super::text::Piece) -> Option<Unit> {
    match (&piece.enclosing_ins, piece.run) {
        (Some(ins), _) => Some(Unit::Ins(ins.node)),
        (None, Some(run)) => Some(Unit::Run(run)),
        (None, None) => None,
    }
}

fn render_plain_run_segments(
    w: &str,
    segments: Vec<RunSegment>,
    track: &TrackChanges,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
) -> Result<String, PatchFault> {
    let mut out = String::new();
    for seg in segments {
        match seg {
            RunSegment::Keep(xml) => out.push_str(&xml),
            RunSegment::Delete { rpr, text } => {
                let attrs = track_attrs(w, next_id()?, track);
                let del_t = text_tag(w, "delText", &text);
                let _ = write!(
                    out,
                    "<{w}:del {attrs}><{w}:r>{rpr}{del_t}</{w}:r></{w}:del>"
                );
            }
            RunSegment::Insert { rpr, text } => {
                let attrs = track_attrs(w, next_id()?, track);
                let ins_t = text_tag(w, "t", &text);
                let _ = write!(
                    out,
                    "<{w}:ins {attrs}><{w}:r>{rpr}{ins_t}</{w}:r></{w}:ins>"
                );
            }
        }
    }
    Ok(out)
}

/// Expands a touched `<w:r>` into unchanged, deleted, and inserted segments.
fn expand_run(ctx: &TextRewriteCtx<'_>, run: NodeId) -> Vec<RunSegment> {
    let doc = ctx.main.doc;
    let rpr = run_rpr_bytes(ctx.main, run);
    let run_pieces = ctx
        .pieces_by_run
        .get(&ctx.main.span(run).start)
        .map_or(&[][..], Vec::as_slice);
    let mut segments = Vec::new();
    for child in doc.child_elements(run) {
        if doc.is(child, W, "rPr") {
            continue;
        }
        let matching_piece = run_pieces
            .iter()
            .copied()
            .find(|&idx| ctx.walk.pieces.get(idx).is_some_and(|p| p.node == child));
        let Some(piece_idx) = matching_piece else {
            let child_xml = ctx.main.text(ctx.main.span(child));
            segments.push(RunSegment::Keep(format!(
                "<{}:r>{rpr}{child_xml}</{}:r>",
                ctx.w, ctx.w
            )));
            continue;
        };
        let cut_indices = ctx
            .touched_by_piece
            .get(&piece_idx)
            .map_or(&[][..], Vec::as_slice);
        expand_piece_cuts(ctx, &rpr, piece_idx, cut_indices, &mut segments);
    }
    segments
}

fn expand_piece_cuts(
    ctx: &TextRewriteCtx<'_>,
    rpr: &str,
    piece_idx: usize,
    cut_indices: &[usize],
    segments: &mut Vec<RunSegment>,
) {
    let Some(piece) = ctx.walk.pieces.get(piece_idx) else {
        return;
    };
    let end = piece.start + piece.elem.text.len();
    let mut cursor = piece.start;
    for &cut_idx in cut_indices {
        let Some(cut) = ctx.placed.get(cut_idx) else {
            continue;
        };
        let from = cut.range.start.clamp(cursor, end);
        push_kept_slice(ctx.w, rpr, piece, cursor, from, segments);
        let to = cut.range.end.clamp(from, end);
        push_deleted_slice(rpr, piece, from, to, segments);
        if cut.last_piece == piece_idx && !cut.with.is_empty() {
            let ins_rpr = ctx
                .walk
                .pieces
                .get(cut.piece)
                .and_then(|p| p.run)
                .map_or_else(|| rpr.to_owned(), |r| run_rpr_bytes(ctx.main, r));
            segments.push(RunSegment::Insert {
                rpr: ins_rpr,
                text: cut.with.to_owned(),
            });
        }
        cursor = to;
    }
    push_kept_slice(ctx.w, rpr, piece, cursor, end, segments);
}

fn push_kept_slice(
    w: &str,
    rpr: &str,
    piece: &super::text::Piece,
    from: usize,
    to: usize,
    segments: &mut Vec<RunSegment>,
) {
    if to <= from {
        return;
    }
    let raw_from = piece.elem.raw_offset(from - piece.start);
    let raw_to = piece.elem.raw_offset(to - piece.start);
    let kept = piece.elem.trimmed.get(raw_from..raw_to).unwrap_or_default();
    if !kept.is_empty() {
        segments.push(RunSegment::Keep(format!(
            "<{w}:r>{rpr}{}</{w}:r>",
            text_tag(w, "t", kept)
        )));
    }
}

fn push_deleted_slice(
    rpr: &str,
    piece: &super::text::Piece,
    from: usize,
    to: usize,
    segments: &mut Vec<RunSegment>,
) {
    if to <= from {
        return;
    }
    let raw_from = piece.elem.raw_offset(from - piece.start);
    let raw_to = piece.elem.raw_offset(to - piece.start);
    let deleted = piece.elem.trimmed.get(raw_from..raw_to).unwrap_or_default();
    if !deleted.is_empty() {
        segments.push(RunSegment::Delete {
            rpr: rpr.to_owned(),
            text: deleted.to_owned(),
        });
    }
}

/// Rewrites a `<w:ins>` (or `<w:moveTo>`) element under `track`:
/// - Same author (`ins_author == track.author`): edits in place without self-nested `<w:del>`,
///   dropping the wrapper altogether if no content remains.
/// - Different author (`ins_author != track.author`): nests `<w:del>` inside the original
///   `<w:ins>` and splits out sibling `<w:ins author="B">` wrappers for inserted text.
fn rewrite_ins(
    ctx: &TextRewriteCtx<'_>,
    ins_node: NodeId,
    track: &TrackChanges,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
) -> Result<String, PatchFault> {
    let ins_author = ctx
        .main
        .doc
        .attribute(ins_node, Some(W), "author")
        .unwrap_or("");
    if ins_author == track.author {
        return Ok(rewrite_ins_same_author(ctx, ins_node));
    }
    rewrite_ins_cross_author(ctx, ins_node, ins_author, track, next_id)
}

fn rewrite_ins_same_author(ctx: &TextRewriteCtx<'_>, ins_node: NodeId) -> String {
    let doc = ctx.main.doc;
    let w = ctx.w;
    let local = doc.element(ins_node).map_or("ins", |e| e.name.local);
    let span = ctx.main.span(ins_node);
    let open_end = start_tag_end(ctx.main.bytes, span.start);
    let open_tag = ctx.main.text(span.start..open_end);
    let close_tag = format!("</{w}:{local}>");

    let mut inner = String::new();
    for child in doc.child_elements(ins_node) {
        let child_span = ctx.main.span(child);
        if doc.is(child, W, "r") && ctx.pieces_by_run.contains_key(&child_span.start) {
            for seg in expand_run(ctx, child) {
                match seg {
                    RunSegment::Keep(xml) => inner.push_str(&xml),
                    RunSegment::Delete { .. } => {}
                    RunSegment::Insert { rpr, text } => {
                        let ins_t = text_tag(w, "t", &text);
                        let _ = write!(inner, "<{w}:r>{rpr}{ins_t}</{w}:r>");
                    }
                }
            }
        } else {
            inner.push_str(&ctx.main.text(child_span));
        }
    }
    if inner.trim().is_empty() {
        return String::new();
    }
    format!("{open_tag}{inner}{close_tag}")
}

fn rewrite_ins_cross_author(
    ctx: &TextRewriteCtx<'_>,
    ins_node: NodeId,
    ins_author: &str,
    track: &TrackChanges,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
) -> Result<String, PatchFault> {
    let doc = ctx.main.doc;
    let w = ctx.w;
    let ins_date = doc.attribute(ins_node, Some(W), "date");
    let local = doc.element(ins_node).map_or("ins", |e| e.name.local);
    let span = ctx.main.span(ins_node);
    let open_tag = ctx
        .main
        .text(span.start..start_tag_end(ctx.main.bytes, span.start));
    let close_tag = format!("</{w}:{local}>");

    let mut out = String::new();
    let mut inside = String::new();
    let mut used_original = false;

    for child in doc.child_elements(ins_node) {
        let child_span = ctx.main.span(child);
        if !(doc.is(child, W, "r") && ctx.pieces_by_run.contains_key(&child_span.start)) {
            inside.push_str(&ctx.main.text(child_span));
            continue;
        }
        for seg in expand_run(ctx, child) {
            match seg {
                RunSegment::Keep(xml) => inside.push_str(&xml),
                RunSegment::Delete { rpr, text } => {
                    let attrs = track_attrs(w, next_id()?, track);
                    let del_t = text_tag(w, "delText", &text);
                    let _ = write!(
                        inside,
                        "<{w}:del {attrs}><{w}:r>{rpr}{del_t}</{w}:r></{w}:del>"
                    );
                }
                RunSegment::Insert { rpr, text } => {
                    flush_ins_chunk(
                        &mut out,
                        &mut inside,
                        &mut used_original,
                        (&open_tag, &close_tag, w, local, ins_author, ins_date),
                        next_id,
                    )?;
                    let attrs = track_attrs(w, next_id()?, track);
                    let ins_t = text_tag(w, "t", &text);
                    let _ = write!(
                        out,
                        "<{w}:ins {attrs}><{w}:r>{rpr}{ins_t}</{w}:r></{w}:ins>"
                    );
                }
            }
        }
    }
    flush_ins_chunk(
        &mut out,
        &mut inside,
        &mut used_original,
        (&open_tag, &close_tag, w, local, ins_author, ins_date),
        next_id,
    )?;
    Ok(out)
}

fn flush_ins_chunk(
    out: &mut String,
    inside: &mut String,
    used_original: &mut bool,
    meta: (&str, &str, &str, &str, &str, Option<&str>),
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
) -> Result<(), PatchFault> {
    let (open_tag, close_tag, w, local, ins_author, ins_date) = meta;
    if inside.trim().is_empty() {
        inside.clear();
        return Ok(());
    }
    if *used_original {
        let tail_id = next_id()?;
        let _ = write!(
            out,
            r#"<{w}:{local} {w}:id="{tail_id}" {w}:author="{}""#,
            escaped(ins_author)
        );
        if let Some(date) = ins_date {
            let _ = write!(out, r#" {w}:date="{}""#, escaped(date));
        }
        out.push('>');
    } else {
        out.push_str(open_tag);
        *used_original = true;
    }
    out.push_str(inside);
    out.push_str(close_tag);
    inside.clear();
    Ok(())
}

/// Exact source bytes of `<w:rPr>` inside `run`, or empty string when absent.
fn run_rpr_bytes(main: &Tree<'_>, run: NodeId) -> String {
    main.doc
        .child(run, W, "rPr")
        .map_or_default(|rpr| main.text(main.span(rpr)))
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

/// Plans tracked-change splices for a node operation (`Add`, `Replace`, `Remove`) on a
/// WordprocessingML element, delegating non-tracked targets (attributes, text nodes, styles,
/// etc.) to [`node::splices`].
pub(super) fn tracked_node_splices(
    tree: &Tree<'_>,
    edit: usize,
    selected: &Selected,
    change: &NodeShape<'_>,
    track: &TrackChanges,
    limits: &XmlLimits,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
) -> Result<Vec<Splice>, PatchFault> {
    let Selected::Element {
        node: target,
        parent,
    } = selected
    else {
        return node::splices(tree, edit, selected, change, limits);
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
        _ => node::splices(tree, edit, selected, change, limits),
    }
}

fn tracked_node_add(
    ctx: &NodeTrackCtx<'_>,
    pos: Option<Position>,
    value: &str,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
) -> Result<Vec<Splice>, PatchFault> {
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
        return node::splices(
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
        let wrapped = wrap_inserted_children(
            parsed,
            value.as_bytes(),
            &elements,
            &w,
            ctx.track,
            next_id,
            0,
        )?;
        return node::splices(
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
        return node::splices(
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
    let frag_bytes = value.as_bytes();
    for elem in elements {
        if parsed.is(elem, W, "p") {
            tracked_xml.push_str(&mark_inserted_paragraph(
                parsed, frag_bytes, elem, ctx.track, next_id, 0,
            )?);
        } else if parsed.is(elem, W, "tr") {
            tracked_xml.push_str(&mark_tracked_row(
                parsed, frag_bytes, elem, "ins", ctx.track, next_id, 0,
            )?);
        } else {
            tracked_xml.push_str(&mark_tracked_table(
                parsed, frag_bytes, elem, "ins", ctx.track, next_id, 0,
            )?);
        }
    }
    let span = ctx.tree.checked_span(ctx.target)?;
    Ok(vec![place_added_splice(
        ctx.tree.bytes,
        ctx.edit,
        span,
        pos,
        tracked_xml,
    )])
}

fn place_added_splice(
    bytes: &[u8],
    edit: usize,
    span: Range<usize>,
    pos: Position,
    xml: String,
) -> Splice {
    match pos {
        Position::Before => Splice {
            edit,
            range: span.start..span.start,
            xml,
            side: Side::Before,
        },
        Position::After => Splice {
            edit,
            range: span.end..span.end,
            xml,
            side: Side::After,
        },
        Position::Prepend | Position::Append => match wrap_empty(bytes, &span, &xml) {
            Some(wrapped) => Splice::new(edit, span, wrapped),
            None if pos == Position::Prepend => {
                let at = start_tag_end(bytes, span.start);
                Splice {
                    edit,
                    range: at..at,
                    xml,
                    side: Side::After,
                }
            }
            None => {
                let at = end_tag_start(bytes, &span);
                Splice {
                    edit,
                    range: at..at,
                    xml,
                    side: Side::Before,
                }
            }
        },
    }
}

fn tracked_node_remove_block(
    ctx: &NodeTrackCtx<'_>,
    expect: Option<&str>,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
) -> Result<Vec<Splice>, PatchFault> {
    if ctx.parent.is_none() {
        return Err(PatchFault::RootElement);
    }
    node::check_expect_element(ctx.tree.doc, ctx.target, expect, ctx.limits)?;
    let span = ctx.tree.checked_span(ctx.target)?;
    let xml = if ctx.tree.doc.is(ctx.target, W, "p") {
        mark_deleted_paragraph(
            ctx.tree.doc,
            ctx.tree.bytes,
            ctx.target,
            ctx.track,
            next_id,
            0,
        )?
    } else if ctx.tree.doc.is(ctx.target, W, "tr") {
        mark_tracked_row(
            ctx.tree.doc,
            ctx.tree.bytes,
            ctx.target,
            "del",
            ctx.track,
            next_id,
            0,
        )?
    } else {
        mark_tracked_table(
            ctx.tree.doc,
            ctx.tree.bytes,
            ctx.target,
            "del",
            ctx.track,
            next_id,
            0,
        )?
    };
    Ok(vec![Splice::new(ctx.edit, span, xml)])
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
) -> Result<Vec<Splice>, PatchFault> {
    let Some((fragment, new_para)) = parse_replacement_element(ctx, value, expect, "p")? else {
        return node::splices(
            ctx.tree,
            ctx.edit,
            ctx.selected,
            &NodeShape::Replace { value, expect },
            ctx.limits,
        );
    };
    let doc = ctx.tree.doc;
    let deleted = mark_deleted_paragraph(doc, ctx.tree.bytes, ctx.target, ctx.track, next_id, 0)?;
    let inserted = mark_inserted_paragraph(
        fragment.document(),
        value.as_bytes(),
        new_para,
        ctx.track,
        next_id,
        0,
    )?;
    let span = ctx.tree.checked_span(ctx.target)?;
    Ok(vec![Splice::new(
        ctx.edit,
        span,
        format!("{deleted}{inserted}"),
    )])
}

/// Preserves `<w:tblPr>` and `<w:tblGrid>` verbatim while marking every `<w:tr>` row in `tbl`
/// as tracked inserted (`"ins"`) or deleted (`"del"`).
fn mark_tracked_table(
    doc: &Document,
    bytes: &[u8],
    tbl: NodeId,
    kind: &str,
    track: &TrackChanges,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
    depth: usize,
) -> Result<String, PatchFault> {
    if depth > MAX_TRACK_DEPTH {
        return Err(PatchFault::TrackChangesDepth {
            limit: MAX_TRACK_DEPTH,
        });
    }
    let w = prefix(doc, tbl)?;
    let span = doc.span(tbl).unwrap_or(0..bytes.len());
    let (open_tag, close_tag) = open_and_close_tags(bytes, &span, &w, "tbl");
    let mut out = open_tag;
    for child in doc.child_elements(tbl) {
        if doc.is(child, W, "tr") {
            out.push_str(&mark_tracked_row(
                doc,
                bytes,
                child,
                kind,
                track,
                next_id,
                depth + 1,
            )?);
        } else {
            out.push_str(slice_str(bytes, doc.span(child).unwrap_or(0..0)));
        }
    }
    out.push_str(&close_tag);
    Ok(out)
}

fn tracked_node_replace_props(
    ctx: &NodeTrackCtx<'_>,
    value: &str,
    expect: Option<&str>,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
) -> Result<Vec<Splice>, PatchFault> {
    let doc = ctx.tree.doc;
    let is_ppr = doc.is(ctx.target, W, "pPr");
    let expected_local = if is_ppr { "pPr" } else { "rPr" };
    let Some((fragment, new_node)) = parse_replacement_element(ctx, value, expect, expected_local)?
    else {
        return node::splices(
            ctx.tree,
            ctx.edit,
            ctx.selected,
            &NodeShape::Replace { value, expect },
            ctx.limits,
        );
    };
    let parsed = fragment.document();
    let w = prefix(doc, ctx.target)?;
    let attrs = track_attrs(&w, next_id()?, ctx.track);
    let old_inner = copy_original_props(ctx.tree, ctx.target, is_ppr);
    let change_tag = if is_ppr { "pPrChange" } else { "rPrChange" };
    let change_xml = format!(
        "<{w}:{change_tag} {attrs}><{w}:{expected_local}>{old_inner}</{w}:{expected_local}></{w}:{change_tag}>"
    );
    let val_bytes = value.as_bytes();
    let new_span = parsed.span(new_node).unwrap_or(0..val_bytes.len());
    let new_xml = append_inside_element(value, val_bytes, &new_span, &change_xml);
    Ok(vec![Splice::new(
        ctx.edit,
        ctx.tree.checked_span(ctx.target)?,
        new_xml,
    )])
}

fn copy_original_props(tree: &Tree<'_>, target: NodeId, is_ppr: bool) -> String {
    let doc = tree.doc;
    if is_ppr {
        // CT_PPrChange/w:pPr takes CT_PPrBase (no rPr, sectPr, or nested pPrChange).
        copy_children(tree, target, &|child| {
            ["rPr", "sectPr", "pPrChange"]
                .iter()
                .any(|local| doc.is(child, W, local))
        })
    } else {
        // CT_RPrChange/w:rPr takes CT_RPrOriginal (no nested rPrChange).
        copy_children(tree, target, &|child| doc.is(child, W, "rPrChange"))
    }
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

/// Wraps an added `<w:p>` element with a tracked paragraph-mark insertion (`<w:pPr><w:rPr><w:ins/>`)
/// and wraps its non-`pPr` content in `<w:ins>`.
fn mark_inserted_paragraph(
    doc: &Document,
    bytes: &[u8],
    para: NodeId,
    track: &TrackChanges,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
    depth: usize,
) -> Result<String, PatchFault> {
    if depth > MAX_TRACK_DEPTH {
        return Err(PatchFault::TrackChangesDepth {
            limit: MAX_TRACK_DEPTH,
        });
    }
    let w = prefix(doc, para)?;
    let mark_id = next_id()?;
    let mark_xml = format!("<{w}:ins {}/>", track_attrs(&w, mark_id, track));
    let span = doc.span(para).unwrap_or(0..bytes.len());
    let (open_tag, close_tag) = open_and_close_tags(bytes, &span, &w, "p");

    let ppr_xml = match doc.child(para, W, "pPr") {
        Some(ppr) => inject_para_rpr_mark(doc, bytes, ppr, &w, "ins", &mark_xml),
        None => format!("<{w}:pPr><{w}:rPr>{mark_xml}</{w}:rPr></{w}:pPr>"),
    };

    let children: Vec<NodeId> = doc
        .child_elements(para)
        .filter(|&child| !doc.is(child, W, "pPr"))
        .collect();
    let wrapped_content =
        wrap_inserted_children(doc, bytes, &children, &w, track, next_id, depth + 1)?;
    Ok(format!("{open_tag}{ppr_xml}{wrapped_content}{close_tag}"))
}

/// The run content that Word reads as nothing when it stands in a paragraph without a run: a tab.
/// A change mark leaves it where it stands, since a mark holds no run content outside a run.
const UNREAD_WITHOUT_RUN: [&str; 1] = ["tab"];

/// Whether `node` is a break that stands in its paragraph without a run, which Word reads as a
/// run of its own without properties.
fn is_break_without_run(doc: &Document, node: NodeId) -> bool {
    doc.is(node, W, "br")
}

/// The break `node`, which stands without a run, in a run of its own without properties.
fn break_in_run(doc: &Document, bytes: &[u8], node: NodeId, w: &str) -> String {
    let markup = slice_str(bytes, doc.span(node).unwrap_or(0..0));
    format!("<{w}:r>{markup}</{w}:r>")
}

/// Wraps paragraph inline children in `<w:ins>` while keeping `<w:fldSimple>` and `<w:hyperlink>`
/// at paragraph level (since ECMA-376 `CT_RunTrackChange` forbids them directly inside `<w:ins>`)
/// and wrapping their inner content instead. A break that stands without a run goes into the
/// insertion in a run of its own, and a tab that stands without a run, which Word reads as
/// nothing, stays outside it.
fn wrap_inserted_children(
    doc: &Document,
    bytes: &[u8],
    children: &[NodeId],
    w: &str,
    track: &TrackChanges,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
    depth: usize,
) -> Result<String, PatchFault> {
    if depth > MAX_TRACK_DEPTH {
        return Err(PatchFault::TrackChangesDepth {
            limit: MAX_TRACK_DEPTH,
        });
    }
    let mut out = String::new();
    let mut run_buf = String::new();
    let flush = |buf: &mut String,
                 out: &mut String,
                 next_id: &mut dyn FnMut() -> Result<i64, PatchFault>|
     -> Result<(), PatchFault> {
        if !buf.trim().is_empty() {
            let id = next_id()?;
            let attrs = track_attrs(w, id, track);
            let _ = write!(out, "<{w}:ins {attrs}>{buf}</{w}:ins>");
        }
        buf.clear();
        Ok(())
    };
    for &child in children {
        if doc.is(child, W, "fldSimple") || doc.is(child, W, "hyperlink") {
            flush(&mut run_buf, &mut out, next_id)?;
            let span = doc.span(child).unwrap_or(0..0);
            let local = doc.element(child).map_or("fldSimple", |e| e.name.local);
            let (open, close) = open_and_close_tags(bytes, &span, w, local);
            let inner_children: Vec<NodeId> = doc.child_elements(child).collect();
            let wrapped_inner =
                wrap_inserted_children(doc, bytes, &inner_children, w, track, next_id, depth + 1)?;
            let _ = write!(out, "{open}{wrapped_inner}{close}");
        } else if is_break_without_run(doc, child) {
            run_buf.push_str(&break_in_run(doc, bytes, child, w));
        } else if UNREAD_WITHOUT_RUN
            .iter()
            .any(|local| doc.is(child, W, local))
        {
            flush(&mut run_buf, &mut out, next_id)?;
            out.push_str(slice_str(bytes, doc.span(child).unwrap_or(0..0)));
        } else {
            run_buf.push_str(slice_str(bytes, doc.span(child).unwrap_or(0..0)));
        }
    }
    flush(&mut run_buf, &mut out, next_id)?;
    Ok(out)
}

/// Marks an inserted (`"ins"`) or deleted (`"del"`) `<w:tr>` with `<w:trPr><w:ins/>` / `<w:del/>`
/// and transforms each `<w:tc>` cell accordingly.
fn mark_tracked_row(
    doc: &Document,
    bytes: &[u8],
    row: NodeId,
    kind: &str,
    track: &TrackChanges,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
    depth: usize,
) -> Result<String, PatchFault> {
    if depth > MAX_TRACK_DEPTH {
        return Err(PatchFault::TrackChangesDepth {
            limit: MAX_TRACK_DEPTH,
        });
    }
    let w = prefix(doc, row)?;
    let mark_id = next_id()?;
    let mark_xml = format!("<{w}:{kind} {}/>", track_attrs(&w, mark_id, track));
    let span = doc.span(row).unwrap_or(0..bytes.len());
    let (open_tag, close_tag) = open_and_close_tags(bytes, &span, &w, "tr");

    let mut out = String::from(&open_tag);
    let has_trpr = doc.child(row, W, "trPr").is_some();
    let mut emitted_trpr = false;
    for child in doc.child_elements(row) {
        if doc.is(child, W, "tblPrEx") {
            out.push_str(slice_str(bytes, doc.span(child).unwrap_or(0..0)));
        } else if doc.is(child, W, "trPr") {
            out.push_str(&inject_ordered_child(
                (doc, bytes),
                child,
                (&w, "trPr"),
                (kind, &mark_xml),
                &|c| doc.is(c, W, "trPrChange") || (kind == "ins" && doc.is(c, W, "del")),
            ));
            emitted_trpr = true;
        } else {
            if !has_trpr && !emitted_trpr {
                let _ = write!(out, "<{w}:trPr>{mark_xml}</{w}:trPr>");
                emitted_trpr = true;
            }
            out.push_str(&transform_row_child(
                (doc, bytes),
                child,
                (&w, kind),
                track,
                next_id,
                depth,
            )?);
        }
    }
    if !has_trpr && !emitted_trpr {
        let _ = write!(out, "<{w}:trPr>{mark_xml}</{w}:trPr>");
    }
    out.push_str(&close_tag);
    Ok(out)
}

fn transform_row_child(
    (doc, bytes): (&Document, &[u8]),
    child: NodeId,
    (w, kind): (&str, &str),
    track: &TrackChanges,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
    depth: usize,
) -> Result<String, PatchFault> {
    if !doc.is(child, W, "tc") {
        return Ok(slice_str(bytes, doc.span(child).unwrap_or(0..0)).to_owned());
    }
    if kind == "ins" {
        wrap_cell_runs_inserted(doc, bytes, child, track, next_id, depth + 1)
    } else {
        mark_deleted_cell(doc, bytes, child, w, track, next_id, depth + 1)
    }
}

/// Wraps runs inside every paragraph of a `<w:tc>` in `<w:ins>`.
fn wrap_cell_runs_inserted(
    doc: &Document,
    bytes: &[u8],
    cell: NodeId,
    track: &TrackChanges,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
    depth: usize,
) -> Result<String, PatchFault> {
    if depth > MAX_TRACK_DEPTH {
        return Err(PatchFault::TrackChangesDepth {
            limit: MAX_TRACK_DEPTH,
        });
    }
    let w = prefix(doc, cell)?;
    let span = doc.span(cell).unwrap_or(0..bytes.len());
    let (open_tag, close_tag) = open_and_close_tags(bytes, &span, &w, "tc");
    let mut out = String::from(&open_tag);
    for child in doc.child_elements(cell) {
        if doc.is(child, W, "p") {
            let p_span = doc.span(child).unwrap_or(0..0);
            let (p_open, p_close) = open_and_close_tags(bytes, &p_span, &w, "p");
            out.push_str(&p_open);
            let mut inline_children = Vec::new();
            for p_child in doc.child_elements(child) {
                if doc.is(p_child, W, "pPr") {
                    out.push_str(slice_str(bytes, doc.span(p_child).unwrap_or(0..0)));
                } else {
                    inline_children.push(p_child);
                }
            }
            out.push_str(&wrap_inserted_children(
                doc,
                bytes,
                &inline_children,
                &w,
                track,
                next_id,
                depth + 1,
            )?);
            out.push_str(&p_close);
        } else {
            out.push_str(slice_str(bytes, doc.span(child).unwrap_or(0..0)));
        }
    }
    out.push_str(&close_tag);
    Ok(out)
}

/// Converts a `<w:p>` into a tracked deletion: marks the paragraph break deleted in
/// `<w:pPr><w:rPr><w:del/>` and converts live runs to `<w:del>` with `<w:delText>`.
fn mark_deleted_paragraph(
    doc: &Document,
    bytes: &[u8],
    para: NodeId,
    track: &TrackChanges,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
    depth: usize,
) -> Result<String, PatchFault> {
    if depth > MAX_TRACK_DEPTH {
        return Err(PatchFault::TrackChangesDepth {
            limit: MAX_TRACK_DEPTH,
        });
    }
    let w = prefix(doc, para)?;
    let mark_id = next_id()?;
    let mark_xml = format!("<{w}:del {}/>", track_attrs(&w, mark_id, track));
    let span = doc.span(para).unwrap_or(0..bytes.len());
    let (open_tag, close_tag) = open_and_close_tags(bytes, &span, &w, "p");

    let ppr_xml = match doc.child(para, W, "pPr") {
        Some(ppr) => inject_para_rpr_mark(doc, bytes, ppr, &w, "del", &mark_xml),
        None => format!("<{w}:pPr><{w}:rPr>{mark_xml}</{w}:rPr></{w}:pPr>"),
    };

    let mut out = format!("{open_tag}{ppr_xml}");
    for child in doc.child_elements(para) {
        if doc.is(child, W, "pPr") {
            continue;
        }
        out.push_str(&mark_deleted_content(
            doc,
            bytes,
            child,
            &w,
            track,
            next_id,
            depth + 1,
        )?);
    }
    out.push_str(&close_tag);
    Ok(out)
}

fn mark_deleted_cell(
    doc: &Document,
    bytes: &[u8],
    cell: NodeId,
    w: &str,
    track: &TrackChanges,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
    depth: usize,
) -> Result<String, PatchFault> {
    if depth > MAX_TRACK_DEPTH {
        return Err(PatchFault::TrackChangesDepth {
            limit: MAX_TRACK_DEPTH,
        });
    }
    let span = doc.span(cell).unwrap_or(0..bytes.len());
    let (open_tag, close_tag) = open_and_close_tags(bytes, &span, w, "tc");
    let mut out = String::from(&open_tag);
    for child in doc.child_elements(cell) {
        if doc.is(child, W, "p") {
            let p_span = doc.span(child).unwrap_or(0..0);
            let (p_open, p_close) = open_and_close_tags(bytes, &p_span, w, "p");
            out.push_str(&p_open);
            for p_child in doc.child_elements(child) {
                if doc.is(p_child, W, "pPr") {
                    out.push_str(slice_str(bytes, doc.span(p_child).unwrap_or(0..0)));
                } else {
                    out.push_str(&mark_deleted_content(
                        doc,
                        bytes,
                        p_child,
                        w,
                        track,
                        next_id,
                        depth + 1,
                    )?);
                }
            }
            out.push_str(&p_close);
        } else {
            out.push_str(slice_str(bytes, doc.span(child).unwrap_or(0..0)));
        }
    }
    out.push_str(&close_tag);
    Ok(out)
}

/// Converts a run or inline container inside a deleted paragraph or cell into tracked deletions,
/// and a break that stands without a run into a deletion of a run of its own.
fn mark_deleted_content(
    doc: &Document,
    bytes: &[u8],
    node: NodeId,
    w: &str,
    track: &TrackChanges,
    next_id: &mut dyn FnMut() -> Result<i64, PatchFault>,
    depth: usize,
) -> Result<String, PatchFault> {
    if depth > MAX_TRACK_DEPTH {
        return Err(PatchFault::TrackChangesDepth {
            limit: MAX_TRACK_DEPTH,
        });
    }
    let span = doc.span(node).unwrap_or(0..0);
    if doc.is(node, W, "del") || doc.is(node, W, "moveFrom") {
        return Ok(slice_str(bytes, span).to_owned());
    }
    if doc.is(node, W, "ins") || doc.is(node, W, "moveTo") {
        let author = doc.attribute(node, Some(W), "author").unwrap_or("");
        if author == track.author {
            return Ok(String::new());
        }
        let local = doc.element(node).map_or("ins", |e| e.name.local);
        let (open_tag, close_tag) = open_and_close_tags(bytes, &span, w, local);
        let mut inner = String::new();
        for child in doc.child_elements(node) {
            inner.push_str(&mark_deleted_content(
                doc,
                bytes,
                child,
                w,
                track,
                next_id,
                depth + 1,
            )?);
        }
        if inner.trim().is_empty() {
            return Ok(String::new());
        }
        return Ok(format!("{open_tag}{inner}{close_tag}"));
    }
    if doc.is(node, W, "r") {
        let id = next_id()?;
        let attrs = track_attrs(w, id, track);
        let converted = convert_run_to_deleted(doc, bytes, node, w);
        return Ok(format!("<{w}:del {attrs}>{converted}</{w}:del>"));
    }
    if is_break_without_run(doc, node) {
        let id = next_id()?;
        let attrs = track_attrs(w, id, track);
        let run = break_in_run(doc, bytes, node, w);
        return Ok(format!("<{w}:del {attrs}>{run}</{w}:del>"));
    }
    if [
        "hyperlink",
        "sdt",
        "sdtContent",
        "smartTag",
        "fldSimple",
        "customXml",
    ]
    .iter()
    .any(|local| doc.is(node, W, local))
    {
        let local = doc.element(node).map_or("hyperlink", |e| e.name.local);
        let (open_tag, close_tag) = open_and_close_tags(bytes, &span, w, local);
        let mut inner = String::new();
        for child in doc.child_elements(node) {
            if doc.is(child, W, "sdtPr") || doc.is(child, W, "sdtEndPr") {
                inner.push_str(slice_str(bytes, doc.span(child).unwrap_or(0..0)));
            } else {
                inner.push_str(&mark_deleted_content(
                    doc,
                    bytes,
                    child,
                    w,
                    track,
                    next_id,
                    depth + 1,
                )?);
            }
        }
        return Ok(format!("{open_tag}{inner}{close_tag}"));
    }
    Ok(slice_str(bytes, span).to_owned())
}

/// Rewrites `<w:t>` → `<w:delText>` and `<w:instrText>` → `<w:delInstrText>` inside a `<w:r>`
/// while preserving all attributes and other children byte-for-byte.
fn convert_run_to_deleted(doc: &Document, bytes: &[u8], run: NodeId, w: &str) -> String {
    let span = doc.span(run).unwrap_or(0..0);
    let (open_tag, close_tag) = open_and_close_tags(bytes, &span, w, "r");
    let mut inner = String::new();
    for child in doc.child_elements(run) {
        let child_span = doc.span(child).unwrap_or(0..0);
        if doc.is(child, W, "t") {
            inner.push_str(&rename_element_tags(bytes, &child_span, "t", "delText"));
        } else if doc.is(child, W, "instrText") {
            inner.push_str(&rename_element_tags(
                bytes,
                &child_span,
                "instrText",
                "delInstrText",
            ));
        } else {
            inner.push_str(slice_str(bytes, child_span));
        }
    }
    format!("{open_tag}{inner}{close_tag}")
}

/// Renames an element's start and end tag local name from `from` to `to` while preserving its
/// namespace prefix, attributes, and inner bytes verbatim.
pub(super) fn rename_element_tags(
    bytes: &[u8],
    span: &Range<usize>,
    from: &str,
    to: &str,
) -> String {
    let raw = slice_str(bytes, span.clone());
    let open_end = start_tag_end(bytes, span.start).saturating_sub(span.start);
    let open_part = raw.get(..open_end).unwrap_or_default();
    let rest = raw.get(open_end..).unwrap_or_default();
    let renamed_open = replace_tag_local(open_part, from, to);
    if rest.is_empty() {
        return renamed_open;
    }
    let close_start = end_tag_start(bytes, span).saturating_sub(span.start);
    let body = raw.get(open_end..close_start).unwrap_or_default();
    let close_part = raw.get(close_start..).unwrap_or_default();
    let renamed_close = replace_tag_local(close_part, from, to);
    format!("{renamed_open}{body}{renamed_close}")
}

/// Replaces the local name `from` with `to` in an opening or closing XML tag.
fn replace_tag_local(tag: &str, from: &str, to: &str) -> String {
    let prefix_len = if tag.starts_with("</") { 2 } else { 1 };
    let after = tag.get(prefix_len..).unwrap_or_default();
    let name_end = after
        .find(|c: char| c.is_whitespace() || matches!(c, '/' | '>'))
        .unwrap_or(after.len());
    let qname = after.get(..name_end).unwrap_or_default();
    let tail = after.get(name_end..).unwrap_or_default();
    let new_qname = match qname.split_once(':') {
        Some((pfx, local)) if local == from => format!("{pfx}:{to}"),
        None if qname == from => to.to_owned(),
        _ => qname.to_owned(),
    };
    let lead = tag.get(..prefix_len).unwrap_or("<");
    format!("{lead}{new_qname}{tail}")
}

/// Injects `<w:ins .../>` or `<w:del .../>` into `<w:pPr><w:rPr>` in exact ECMA-376 `CT_PPr`
/// and `CT_ParaRPr` sequence order.
fn inject_para_rpr_mark(
    doc: &Document,
    bytes: &[u8],
    ppr: NodeId,
    w: &str,
    kind: &str,
    mark_xml: &str,
) -> String {
    let span = doc.span(ppr).unwrap_or(0..0);
    let (open_tag, close_tag) = open_and_close_tags(bytes, &span, w, "pPr");
    let mut out = String::from(&open_tag);
    let has_rpr = doc.child(ppr, W, "rPr").is_some();
    let mut emitted_rpr = false;
    for child in doc.child_elements(ppr) {
        if doc.is(child, W, "rPr") {
            out.push_str(&inject_ordered_child(
                (doc, bytes),
                child,
                (w, "rPr"),
                (kind, mark_xml),
                &|c| !(kind == "del" && doc.is(c, W, "ins")),
            ));
            emitted_rpr = true;
        } else if (doc.is(child, W, "sectPr") || doc.is(child, W, "pPrChange"))
            && !has_rpr
            && !emitted_rpr
        {
            let _ = write!(out, "<{w}:rPr>{mark_xml}</{w}:rPr>");
            emitted_rpr = true;
            out.push_str(slice_str(bytes, doc.span(child).unwrap_or(0..0)));
        } else {
            out.push_str(slice_str(bytes, doc.span(child).unwrap_or(0..0)));
        }
    }
    if !has_rpr && !emitted_rpr {
        let _ = write!(out, "<{w}:rPr>{mark_xml}</{w}:rPr>");
    }
    out.push_str(&close_tag);
    out
}

/// Inserts or replaces a child of `kind` inside `parent` before the first child matching
/// `insert_before` (or at the end if none matches), preserving every other child verbatim.
fn inject_ordered_child(
    (doc, bytes): (&Document, &[u8]),
    parent: NodeId,
    (w, local): (&str, &str),
    (kind, mark_xml): (&str, &str),
    insert_before: &dyn Fn(NodeId) -> bool,
) -> String {
    let span = doc.span(parent).unwrap_or(0..0);
    let (open_tag, close_tag) = open_and_close_tags(bytes, &span, w, local);
    let mut out = String::from(&open_tag);
    let mut inserted = false;
    for child in doc.child_elements(parent) {
        if doc.is(child, W, kind) {
            out.push_str(mark_xml);
            inserted = true;
            continue;
        }
        if !inserted && insert_before(child) {
            out.push_str(mark_xml);
            inserted = true;
        }
        out.push_str(slice_str(bytes, doc.span(child).unwrap_or(0..0)));
    }
    if !inserted {
        out.push_str(mark_xml);
    }
    out.push_str(&close_tag);
    out
}

/// Returns the opening tag (expanded if self-closing) and closing tag for the element at `span`.
pub(super) fn open_and_close_tags(
    bytes: &[u8],
    span: &Range<usize>,
    w: &str,
    local: &str,
) -> (String, String) {
    let open_end = start_tag_end(bytes, span.start);
    if open_end == span.end && bytes.get(open_end.saturating_sub(2)) == Some(&b'/') {
        let open_no_slash = slice_str(bytes, span.start..open_end.saturating_sub(2)).trim_end();
        let name = open_no_slash
            .trim_start_matches('<')
            .split(|c: char| c.is_whitespace())
            .next()
            .filter(|s| !s.is_empty())
            .map_or_else(|| format!("{w}:{local}"), str::to_owned);
        return (format!("{open_no_slash}>"), format!("</{name}>"));
    }
    let open_tag = slice_str(bytes, span.start..open_end).to_owned();
    let close_start = end_tag_start(bytes, span);
    let close_tag = slice_str(bytes, close_start..span.end).to_owned();
    (open_tag, close_tag)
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
    mark_inserted_paragraph(parsed, xml.as_bytes(), para, track, next_id, 0)
}

fn slice_str(bytes: &[u8], range: Range<usize>) -> &str {
    bytes
        .get(range)
        .and_then(|s| std::str::from_utf8(s).ok())
        .unwrap_or_default()
}
