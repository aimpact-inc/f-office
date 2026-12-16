//! The marks of a comment in the main document part (ECMA-376 Part 1, 17.13.4): the start and
//! the end of its range and the run of its reference, around the content of a paragraph or
//! around the one range of its text. A mark that falls inside a run cuts the run in two,
//! each part with the run's properties.

use std::fmt::Write as _;

use f_office_xml::NodeId;

use super::PatchFault;
use super::build::{check_fragment, content_after, prefix, text_element};
use super::text::{MatchEnd, match_ends};
use super::tree::Tree;
use crate::ns::W;
use crate::transaction::lower::rewrite::{Place, Rewrite};

/// Where a mark falls in its run.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fall {
    /// Before the run's first content.
    Before,
    /// After the run's last content.
    After,
    /// Inside the run, which it cuts.
    Inside,
}

/// The rewrites of the marks of the comment `id` of the operation `edit` on the paragraph
/// `paragraph`: around its content, or around the one range of its text that equals `find`.
pub(super) fn marks(
    main: &Tree<'_>,
    paragraph: NodeId,
    (edit, id): (usize, i64),
    find: Option<&str>,
) -> Result<Vec<Rewrite>, PatchFault> {
    let w = prefix(main.doc, paragraph)?;
    let start = format!(r#"<{w}:commentRangeStart {w}:id="{id}"/>"#);
    let end = format!(
        r#"<{w}:commentRangeEnd {w}:id="{id}"/><{w}:r><{w}:commentReference {w}:id="{id}"/></{w}:r>"#
    );
    let Some(find) = find else {
        return Ok(around_content(main, paragraph, edit, (start, end)));
    };
    let (first, last) = match_ends(main, paragraph, find)?;
    let run_of = |end: &MatchEnd| {
        main.parent(end.node)
            .filter(|&run| main.doc.is(run, W, "r"))
            .ok_or(PatchFault::WrongKind {
                needs: "a range of text in runs",
            })
    };
    let (start_run, end_run) = (run_of(&first)?, run_of(&last)?);
    if start_run == end_run {
        return in_run(main, (edit, start_run), &[(first, &start), (last, &end)]);
    }
    let mut rewrites = in_run(main, (edit, start_run), &[(first, &start)])?;
    rewrites.extend(in_run(main, (edit, end_run), &[(last, &end)])?);
    Ok(rewrites)
}

/// The marks `start` and `end` of the operation `edit` around the content of `paragraph`,
/// after its properties: together when the paragraph has no content there.
fn around_content(
    main: &Tree<'_>,
    paragraph: NodeId,
    edit: usize,
    (start, end): (String, String),
) -> Vec<Rewrite> {
    let span = main.span(paragraph);
    let key = main.key(paragraph);
    let properties = main.doc.child(paragraph, W, "pPr");
    let first = properties.map_or(Place::First(key), |ppr| Place::After(main.key(ppr)));
    match content_after(main.bytes, &span, properties.map(|ppr| main.span(ppr))) {
        Some(content) if content.is_empty() => {
            vec![Rewrite::new(edit, first, format!("{start}{end}"))]
        }
        Some(_) => vec![
            Rewrite::new(edit, first, start),
            Rewrite::new(edit, Place::Last(key), end),
        ],
        None => vec![Rewrite::new(
            edit,
            Place::Last(key),
            format!("{start}{end}"),
        )],
    }
}

/// The rewrites of the marks `cuts` of the operation `edit` in the run `run`, each at its end
/// of the match: next to the run when each falls before or after its content, else the run
/// written again in parts.
fn in_run(
    main: &Tree<'_>,
    (edit, run): (usize, NodeId),
    cuts: &[(MatchEnd, &str)],
) -> Result<Vec<Rewrite>, PatchFault> {
    let doc = main.doc;
    let content: Vec<NodeId> = doc
        .child_elements(run)
        .filter(|&child| !doc.is(child, W, "rPr"))
        .collect();
    let fall = |end: &MatchEnd| {
        if end.offset == 0 && content.first() == Some(&end.node) {
            Fall::Before
        } else if end.offset == end.length && content.last() == Some(&end.node) {
            Fall::After
        } else {
            Fall::Inside
        }
    };
    let key = main.key(run);
    if cuts.iter().all(|(end, _)| fall(end) != Fall::Inside) {
        return Ok(cuts
            .iter()
            .map(|(end, xml)| {
                let place = if fall(end) == Fall::Before {
                    Place::Before(key)
                } else {
                    Place::After(key)
                };
                Rewrite::new(edit, place, (*xml).to_owned())
            })
            .collect());
    }
    let w = prefix(doc, run)?;
    let properties = doc
        .child(run, W, "rPr")
        .map_or_default(|rpr| main.text(main.span(rpr)));
    let mut out = String::new();
    let mut current = String::new();
    let flush = |out: &mut String, current: &mut String| {
        if !current.is_empty() {
            let _ = write!(out, "<{w}:r>{properties}{current}</{w}:r>");
            current.clear();
        }
    };
    for child in content {
        let mut here: Vec<&(MatchEnd, &str)> =
            cuts.iter().filter(|(end, _)| end.node == child).collect();
        if here.is_empty() {
            current.push_str(&main.text(main.span(child)));
            continue;
        }
        here.sort_by_key(|(end, _)| end.offset);
        let text = crate::body::read_text_element(doc, child, main.preserve_space(child)).trimmed;
        let mut cursor = 0;
        for (end, xml) in here {
            let piece = text.get(cursor..end.offset).unwrap_or_default();
            if !piece.is_empty() {
                current.push_str(&text_element(&w, piece));
            }
            flush(&mut out, &mut current);
            out.push_str(xml);
            cursor = end.offset;
        }
        let rest = text.get(cursor..).unwrap_or_default();
        if !rest.is_empty() {
            current.push_str(&text_element(&w, rest));
        }
    }
    flush(&mut out, &mut current);
    check_fragment(main, run, &out)?;
    Ok(vec![Rewrite::node(edit, key, out)])
}
