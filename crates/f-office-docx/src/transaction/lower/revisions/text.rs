//! The tracked edits of ranges of a paragraph's text: each run or insertion that a range
//! touches, written again with the text that the range takes away in deletions and its new text
//! in insertions. An insertion of the stamp's author changes in place; one of another author
//! keeps the deletions inside it and takes the new text in insertions of its own beside it.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use f_office_xml::escaped;

use super::{NextId, RevisionStamp, TrackFault, text_tag, track_attrs};
use crate::ns::W;
use crate::source_tree::MarkupTree;
use crate::text_source::{Piece, PlacedCut, Walk};
use crate::transaction::lower::tags::start_tag_end;

/// A run or an insertion of a paragraph that tracked edits of its text write again: the node,
/// the first operation whose range touches it, and its new markup.
pub(crate) struct TrackedUnit<N> {
    /// The run or the insertion.
    pub(crate) node: N,
    /// The index of the first operation whose range touches it, from 0.
    pub(crate) edit: usize,
    /// Its new markup: none when nothing stays of an insertion.
    pub(crate) xml: String,
}

/// The check of the new markup of a unit, which the writing of the next unit waits for.
pub(crate) type UnitCheck<'c, N, E> = dyn FnMut(N, &str) -> Result<(), E> + 'c;

/// Why a tracked edit of text could not be written, with the operation whose range it is.
pub(crate) struct UnitFault<E> {
    /// The index of the operation, from 0.
    pub(crate) edit: usize,
    /// What failed.
    pub(crate) fault: E,
}

/// A top-level unit of a paragraph that tracked edits of its text write again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit<N> {
    /// A run outside any insertion.
    Run(N),
    /// An insertion (`w:ins` or `w:moveTo`) that holds a touched run.
    Ins(N),
}

/// One part of a touched run as the edits write it again.
enum RunSegment {
    /// Markup of the run that stays, in its run.
    Keep(String),
    /// Deleted text with the run's properties (the markup of its `w:rPr`, none when it has none).
    Delete { rpr: String, text: String },
    /// New text with the properties of the run where the range starts.
    Insert { rpr: String, text: String },
}

/// The units that the cuts touch, by their node, each with the first operation that touches
/// it; the cuts of each touched piece; and the touched pieces of each run.
struct TouchedText<N> {
    units: BTreeMap<N, (Unit<N>, usize)>,
    touched_by_piece: BTreeMap<usize, Vec<usize>>,
    pieces_by_run: BTreeMap<N, Vec<usize>>,
}

/// What the writing of the touched units reads.
struct TextRewriteCtx<'a, T: MarkupTree> {
    tree: &'a T,
    w: &'a str,
    walk: &'a Walk<T::Node>,
    placed: &'a [PlacedCut<'a>],
    touched_by_piece: &'a BTreeMap<usize, Vec<usize>>,
    pieces_by_run: &'a BTreeMap<T::Node, Vec<usize>>,
}

/// The touched units of the paragraph whose walk is `walk` with the cuts `placed` in it, each
/// written again with the changes tracked under `stamp`, in the order of the paragraph. `check`
/// checks each new markup, which must not be empty, before the next unit is written.
pub(crate) fn tracked_text<T: MarkupTree, E: From<TrackFault>>(
    tree: &T,
    w: &str,
    (walk, placed): (&Walk<T::Node>, &[PlacedCut<'_>]),
    stamp: RevisionStamp<'_>,
    next_id: &mut NextId<'_, E>,
    check: &mut UnitCheck<'_, T::Node, E>,
) -> Result<Vec<TrackedUnit<T::Node>>, UnitFault<E>> {
    let touched = collect_touched_units(walk, placed).map_err(|(edit, fault)| UnitFault {
        edit,
        fault: fault.into(),
    })?;
    let ctx = TextRewriteCtx {
        tree,
        w,
        walk,
        placed,
        touched_by_piece: &touched.touched_by_piece,
        pieces_by_run: &touched.pieces_by_run,
    };
    let mut units = Vec::new();
    for (_, (unit, edit)) in touched.units {
        let at = |fault| UnitFault { edit, fault };
        let (node, xml) = match unit {
            Unit::Run(run) => {
                let segments = expand_run(&ctx, run);
                let out = render_plain_run_segments(w, segments, stamp, next_id).map_err(at)?;
                check(run, &out).map_err(at)?;
                (run, out)
            }
            Unit::Ins(ins) => {
                let out = rewrite_ins(&ctx, ins, stamp, next_id).map_err(at)?;
                if !out.is_empty() {
                    check(ins, &out).map_err(at)?;
                }
                (ins, out)
            }
        };
        units.push(TrackedUnit { node, edit, xml });
    }
    Ok(units)
}

/// The units that the cuts `placed` touch in the walk `walk`, or the operation of a cut that
/// touches text outside a run.
fn collect_touched_units<N: Copy + Ord>(
    walk: &Walk<N>,
    placed: &[PlacedCut<'_>],
) -> Result<TouchedText<N>, (usize, TrackFault)> {
    let mut units: BTreeMap<N, (Unit<N>, usize)> = BTreeMap::new();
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
            let unit = piece_unit(piece).ok_or((cut.edit, TrackFault::NotInRun))?;
            let node = match unit {
                Unit::Run(n) | Unit::Ins(n) => n,
            };
            units
                .entry(node)
                .and_modify(|(_, e)| *e = (*e).min(cut.edit))
                .or_insert((unit, cut.edit));
        }
    }
    let mut pieces_by_run: BTreeMap<N, Vec<usize>> = BTreeMap::new();
    for &piece_idx in touched_by_piece.keys() {
        if let Some(run) = walk.pieces.get(piece_idx).and_then(|p| p.run) {
            pieces_by_run.entry(run).or_default().push(piece_idx);
        }
    }
    Ok(TouchedText {
        units,
        touched_by_piece,
        pieces_by_run,
    })
}

/// The unit that holds `piece`: its insertion, or its run outside any insertion.
fn piece_unit<N: Copy>(piece: &Piece<N>) -> Option<Unit<N>> {
    match (&piece.enclosing_ins, piece.run) {
        (Some(ins), _) => Some(Unit::Ins(ins.node)),
        (None, Some(run)) => Some(Unit::Run(run)),
        (None, None) => None,
    }
}

/// The markup of the parts of a touched run outside any insertion, its deletions and
/// insertions tracked under `stamp`.
fn render_plain_run_segments<E: From<TrackFault>>(
    w: &str,
    segments: Vec<RunSegment>,
    stamp: RevisionStamp<'_>,
    next_id: &mut NextId<'_, E>,
) -> Result<String, E> {
    let mut out = String::new();
    for seg in segments {
        match seg {
            RunSegment::Keep(xml) => out.push_str(&xml),
            RunSegment::Delete { rpr, text } => {
                let attrs = track_attrs(w, next_id()?, stamp);
                let del_t = text_tag(w, "delText", &text);
                let _ = write!(
                    out,
                    "<{w}:del {attrs}><{w}:r>{rpr}{del_t}</{w}:r></{w}:del>"
                );
            }
            RunSegment::Insert { rpr, text } => {
                let attrs = track_attrs(w, next_id()?, stamp);
                let ins_t = new_text(w, &text);
                let _ = write!(
                    out,
                    "<{w}:ins {attrs}><{w}:r>{rpr}{ins_t}</{w}:r></{w}:ins>"
                );
            }
        }
    }
    Ok(out)
}

/// The touched run `run` as the parts that stay, the deleted text and the new text.
fn expand_run<T: MarkupTree>(ctx: &TextRewriteCtx<'_, T>, run: T::Node) -> Vec<RunSegment> {
    let tree = ctx.tree;
    let rpr = run_rpr(tree, run);
    let run_pieces = ctx.pieces_by_run.get(&run).map_or(&[][..], Vec::as_slice);
    let mut segments = Vec::new();
    for child in tree.element_children(run) {
        if tree.is(child, W, "rPr") {
            continue;
        }
        let matching_piece = run_pieces
            .iter()
            .copied()
            .find(|&idx| ctx.walk.pieces.get(idx).is_some_and(|p| p.node == child));
        let Some(piece_idx) = matching_piece else {
            let child_xml = tree.markup(child);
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

/// The parts of the touched piece `piece_idx` that the cuts `cut_indices` make: the text that
/// stays, the text that they take away and their new text.
fn expand_piece_cuts<T: MarkupTree>(
    ctx: &TextRewriteCtx<'_, T>,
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
                .map_or_else(|| rpr.to_owned(), |r| run_rpr(ctx.tree, r));
            segments.push(RunSegment::Insert {
                rpr: ins_rpr,
                text: cut.with.to_owned(),
            });
        }
        cursor = to;
    }
    push_kept_slice(ctx.w, rpr, piece, cursor, end, segments);
}

/// The text of `piece` from `from` to `to` in the paragraph's text, kept in a run of its own.
fn push_kept_slice<N>(
    w: &str,
    rpr: &str,
    piece: &Piece<N>,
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

/// The text of `piece` from `from` to `to` in the paragraph's text, deleted.
fn push_deleted_slice<N>(
    rpr: &str,
    piece: &Piece<N>,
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

/// The insertion `ins_node` (`w:ins` or `w:moveTo`) written again under `stamp`:
/// - of the stamp's author, changed in place without a deletion inside it, and gone when
///   nothing stays in it;
/// - of another author, with deletions inside it and the new text in insertions of the stamp's
///   author beside it, the insertion split around them.
fn rewrite_ins<T: MarkupTree, E: From<TrackFault>>(
    ctx: &TextRewriteCtx<'_, T>,
    ins_node: T::Node,
    stamp: RevisionStamp<'_>,
    next_id: &mut NextId<'_, E>,
) -> Result<String, E> {
    let ins_author = ctx
        .tree
        .attribute(ins_node, Some(W), "author")
        .unwrap_or("");
    if ins_author == stamp.author {
        return Ok(rewrite_ins_same_author(ctx, ins_node));
    }
    rewrite_ins_cross_author(ctx, ins_node, ins_author, stamp, next_id)
}

/// The start tag of the element `node` as written.
fn start_tag<T: MarkupTree>(tree: &T, node: T::Node) -> String {
    let markup = tree.markup(node);
    let end = start_tag_end(markup.as_bytes(), 0);
    markup.get(..end).unwrap_or_default().to_owned()
}

/// The insertion `ins_node` of the stamp's author, its touched runs changed in place.
fn rewrite_ins_same_author<T: MarkupTree>(
    ctx: &TextRewriteCtx<'_, T>,
    ins_node: T::Node,
) -> String {
    let tree = ctx.tree;
    let w = ctx.w;
    let local = tree.local_name(ins_node).unwrap_or("ins");
    let open_tag = start_tag(tree, ins_node);
    let close_tag = format!("</{w}:{local}>");
    let mut inner = String::new();
    for child in tree.element_children(ins_node) {
        if !(tree.is(child, W, "r") && ctx.pieces_by_run.contains_key(&child)) {
            inner.push_str(&tree.markup(child));
            continue;
        }
        for seg in expand_run(ctx, child) {
            match seg {
                RunSegment::Keep(xml) => inner.push_str(&xml),
                RunSegment::Delete { .. } => {}
                RunSegment::Insert { rpr, text } => {
                    let ins_t = new_text(w, &text);
                    let _ = write!(inner, "<{w}:r>{rpr}{ins_t}</{w}:r>");
                }
            }
        }
    }
    if inner.trim().is_empty() {
        return String::new();
    }
    format!("{open_tag}{inner}{close_tag}")
}

/// The insertion `ins_node` of another author, `ins_author`, with deletions of the stamp's
/// author inside it and the new text in insertions of the stamp's author beside it.
fn rewrite_ins_cross_author<T: MarkupTree, E: From<TrackFault>>(
    ctx: &TextRewriteCtx<'_, T>,
    ins_node: T::Node,
    ins_author: &str,
    stamp: RevisionStamp<'_>,
    next_id: &mut NextId<'_, E>,
) -> Result<String, E> {
    let tree = ctx.tree;
    let w = ctx.w;
    let ins_date = tree.attribute(ins_node, Some(W), "date");
    let local = tree.local_name(ins_node).unwrap_or("ins");
    let open_tag = start_tag(tree, ins_node);
    let close_tag = format!("</{w}:{local}>");
    let meta = (
        open_tag.as_str(),
        close_tag.as_str(),
        w,
        local,
        ins_author,
        ins_date,
    );
    let mut out = String::new();
    let mut inside = String::new();
    let mut used_original = false;
    for child in tree.element_children(ins_node) {
        if !(tree.is(child, W, "r") && ctx.pieces_by_run.contains_key(&child)) {
            inside.push_str(&tree.markup(child));
            continue;
        }
        for seg in expand_run(ctx, child) {
            match seg {
                RunSegment::Keep(xml) => inside.push_str(&xml),
                RunSegment::Delete { rpr, text } => {
                    let attrs = track_attrs(w, next_id()?, stamp);
                    let del_t = text_tag(w, "delText", &text);
                    let _ = write!(
                        inside,
                        "<{w}:del {attrs}><{w}:r>{rpr}{del_t}</{w}:r></{w}:del>"
                    );
                }
                RunSegment::Insert { rpr, text } => {
                    flush_ins_chunk(&mut out, &mut inside, &mut used_original, meta, next_id)?;
                    let attrs = track_attrs(w, next_id()?, stamp);
                    let ins_t = new_text(w, &text);
                    let _ = write!(
                        out,
                        "<{w}:ins {attrs}><{w}:r>{rpr}{ins_t}</{w}:r></{w}:ins>"
                    );
                }
            }
        }
    }
    flush_ins_chunk(&mut out, &mut inside, &mut used_original, meta, next_id)?;
    Ok(out)
}

/// Writes the content `inside` of an insertion of another author that stays, in the insertion
/// as written the first time and in a new insertion of that author and date after that.
fn flush_ins_chunk<E>(
    out: &mut String,
    inside: &mut String,
    used_original: &mut bool,
    meta: (&str, &str, &str, &str, &str, Option<&str>),
    next_id: &mut NextId<'_, E>,
) -> Result<(), E> {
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

/// The content of a run of the new text `text`, as Word writes typed text: its text in `w:t`
/// elements, each tab as a `w:tab` element and each line feed as a `w:br` element.
pub(crate) fn new_text(w: &str, text: &str) -> String {
    let mut out = String::new();
    let mut start = 0;
    for (at, ch) in text.match_indices(['\t', '\n']) {
        if start < at {
            out.push_str(&text_tag(w, "t", text.get(start..at).unwrap_or_default()));
        }
        let local = if ch == "\t" { "tab" } else { "br" };
        let _ = write!(out, "<{w}:{local}/>");
        start = at + 1;
    }
    if start < text.len() || out.is_empty() {
        out.push_str(&text_tag(w, "t", text.get(start..).unwrap_or_default()));
    }
    out
}

/// The markup of the `w:rPr` of `run` as written, or none when it has none.
fn run_rpr<T: MarkupTree>(tree: &T, run: T::Node) -> String {
    tree.element_children(run)
        .find(|&child| tree.is(child, W, "rPr"))
        .map_or_else(String::new, |rpr| tree.markup(rpr).into_owned())
}
