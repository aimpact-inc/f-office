//! Convergence bridge routing overlapping v1 plain-text body-paragraph edits in
//! [`super::apply`] directly through [`crate::editable::EditableDoc`], eliminating dual-engine
//! drift between one-shot CLI/MCP edits and the interactive editor core.

use std::collections::HashSet;

use f_office_docx::package_check::PackageCheck;
use f_office_opc::Package;

use crate::editable::{
    BlockNode, DocPosition, DocRange, EditableDoc, InlineNode, NodeId, StoryId, TrackingAuthor,
};
use crate::{Address, AddressStep, Target, TextBlock, TextBlockKind, Warned, Warning, Warnings};

use super::{
    At, EditError, EditFault, EditOptions, Edited, ExpectedBlocks, Operation, Payload, Position,
    Verb, added_errors, signed, whole,
};

/// One validated v1 body-paragraph text operation ready to execute on [`EditableDoc`].
struct PlannedTextOp {
    address: Address,
    node_id: NodeId,
    start: usize,
    end: usize,
    find: String,
    with: String,
    replacement: String,
}

enum TrackingMode {
    Off,
    Tracked(TrackingAuthor),
}

/// Attempts to execute `operations` through [`EditableDoc`] when every operation is a v1
/// top-level body-paragraph plain-text edit (direct or tracked without `settings.xml` toggle).
///
/// Returns `None` when any operation targets raw XML paths, tables, headers/footers, comments,
/// inline pictures, whole parts, review actions, overlapping spans, or malformed/ambiguous inputs
/// so the RFC 5261 XML-patch planner handles those with its full diagnostic surface.
pub(super) fn try_apply_via_editable(
    docx: &[u8],
    package: &Package,
    blocks: &[TextBlock],
    operations: &[Operation],
    target: Target,
    options: &EditOptions,
) -> Option<Result<Warned<Edited>, EditError>> {
    if operations.is_empty() || blocks.is_empty() || !operations.iter().all(is_eligible_op) {
        return None;
    }
    let tracking = resolve_tracking_author(options)?;
    let mut doc = EditableDoc::from_docx_bytes(docx).ok()?;
    let planned = plan_ops(&doc, blocks, operations)?;
    if let TrackingMode::Tracked(author) = tracking {
        doc.set_track_changes(Some(author));
    }
    let expected_replacements = execute_planned_ops(&mut doc, planned)?;
    let bytes = doc.to_docx_bytes().ok()?;
    Some(finalize_edited_docx(
        docx,
        bytes,
        package,
        blocks,
        &expected_replacements,
        target,
        options,
    ))
}

fn resolve_tracking_author(options: &EditOptions) -> Option<TrackingMode> {
    let Some(tc) = &options.track_changes else {
        return Some(TrackingMode::Off);
    };
    let date = tc.date.as_deref()?;
    if tc.enable_in_settings || tc.author.trim().is_empty() || !is_iso_utc_timestamp(date) {
        return None;
    }
    Some(TrackingMode::Tracked(TrackingAuthor {
        author: tc.author.clone(),
        date: date.to_owned(),
    }))
}

fn execute_planned_ops(
    doc: &mut EditableDoc,
    planned: Vec<PlannedTextOp>,
) -> Option<Vec<(Address, String, String)>> {
    let mut expected_replacements = Vec::with_capacity(planned.len());
    for op in planned {
        let range = DocRange::new(
            DocPosition::new(StoryId::Body, op.node_id, op.start),
            DocPosition::new(StoryId::Body, op.node_id, op.end),
        );
        let replace_props = (!op.replacement.is_empty())
            .then(|| {
                doc.paragraph(StoryId::Body, op.node_id)
                    .map(|p| p.direct_run_props_at(op.start))
            })
            .flatten();
        let insert_at = if op.start < op.end {
            doc.delete_range(range).ok()?
        } else {
            DocPosition::new(StoryId::Body, op.node_id, op.start)
        };
        if !op.replacement.is_empty() {
            doc.insert_text(insert_at, &op.replacement, replace_props.as_ref())
                .ok()?;
        }
        expected_replacements.push((op.address, op.find, op.with));
    }
    Some(expected_replacements)
}

fn finalize_edited_docx(
    docx: &[u8],
    bytes: Vec<u8>,
    package: &Package,
    blocks: &[TextBlock],
    expected_replacements: &[(Address, String, String)],
    target: Target,
    options: &EditOptions,
) -> Result<Warned<Edited>, EditError> {
    let check = PackageCheck::of(target).map_err(|error| whole(EditFault::Configuration(error)))?;
    let added = added_errors(check, (docx, &bytes), &options.limits.package)?;
    if !added.is_empty() {
        return Err(whole(EditFault::AddsErrors(added)));
    }
    let mut warnings = Warnings::new();
    if signed(package) {
        warnings.push(Warning::SignatureBroken);
    }
    let expected = Some(ExpectedBlocks::from_text_replacements(
        blocks,
        expected_replacements,
    ));
    Ok(Warned::new(
        Edited {
            docx: bytes,
            expected,
        },
        warnings,
    ))
}

fn has_valid_value_payload(payload: Option<&Payload>) -> bool {
    matches!(payload, Some(Payload::Value(v)) if is_valid_xml_text(v))
}

fn is_eligible_op(op: &Operation) -> bool {
    let has_meta = op.part.is_some() || op.expect.is_some() || op.rel.is_some();
    let is_top_para = matches!(
        &op.at,
        Some(At::Address(addr)) if matches!(addr.steps(), [AddressStep::Paragraph(_)])
    );
    let has_needle = op.text.as_deref().is_some_and(|t| !t.is_empty());
    if has_meta || !is_top_para || !has_needle {
        return false;
    }
    match op.verb {
        Verb::Replace => op.pos.is_none() && has_valid_value_payload(op.payload.as_ref()),
        Verb::Remove => op.pos.is_none() && op.payload.is_none(),
        Verb::Add => {
            matches!(op.pos, Some(Position::Before | Position::After))
                && has_valid_value_payload(op.payload.as_ref())
        }
        _ => false,
    }
}

fn plan_ops(
    doc: &EditableDoc,
    blocks: &[TextBlock],
    operations: &[Operation],
) -> Option<Vec<PlannedTextOp>> {
    let body = doc.story(StoryId::Body)?;
    let mut seen_nodes = HashSet::new();
    let mut planned = Vec::with_capacity(operations.len());

    for op in operations {
        let Some(At::Address(addr)) = &op.at else {
            return None;
        };
        let [AddressStep::Paragraph(p_num)] = addr.steps() else {
            return None;
        };
        let block = blocks.iter().find(|b| &b.address == addr)?;
        let TextBlockKind::Paragraph {
            text: block_text, ..
        } = &block.kind
        else {
            return None;
        };
        let para = nth_top_paragraph(&body.blocks, p_num.get())?;
        if !seen_nodes.insert(para.id) || !is_plain_runs_only(&para.children) {
            return None;
        }
        let para_text = para.plain_text();
        if para_text != *block_text {
            return None;
        }
        let needle = op.text.as_deref()?;
        let (match_start, match_end) = unique_match_span(&para_text, needle)?;
        let planned_op =
            build_planned_op(addr.clone(), para.id, (match_start, match_end), needle, op)?;
        planned.push(planned_op);
    }
    Some(planned)
}

fn build_planned_op(
    address: Address,
    node_id: NodeId,
    (match_start, match_end): (usize, usize),
    needle: &str,
    op: &Operation,
) -> Option<PlannedTextOp> {
    let value = match &op.payload {
        Some(Payload::Value(v)) => v.as_str(),
        None => "",
        _ => return None,
    };
    match op.verb {
        Verb::Replace => Some(PlannedTextOp {
            address,
            node_id,
            start: match_start,
            end: match_end,
            find: needle.to_owned(),
            with: value.to_owned(),
            replacement: value.to_owned(),
        }),
        Verb::Remove => Some(PlannedTextOp {
            address,
            node_id,
            start: match_start,
            end: match_end,
            find: needle.to_owned(),
            with: String::new(),
            replacement: String::new(),
        }),
        Verb::Add => match op.pos {
            Some(Position::Before) => Some(PlannedTextOp {
                address,
                node_id,
                start: match_start,
                end: match_start,
                find: needle.to_owned(),
                with: format!("{value}{needle}"),
                replacement: value.to_owned(),
            }),
            Some(Position::After) => Some(PlannedTextOp {
                address,
                node_id,
                start: match_end,
                end: match_end,
                find: needle.to_owned(),
                with: format!("{needle}{value}"),
                replacement: value.to_owned(),
            }),
            _ => None,
        },
        _ => None,
    }
}

/// Finds the 1-based `ordinal`-th top-level `<w:p>` paragraph block in `blocks`.
///
/// Returns `None` if an opaque paragraph (such as a locked SDT or math paragraph) appears at or
/// before `ordinal`, so paragraph numbering stays strictly aligned with `TextBlock` addresses.
fn nth_top_paragraph(
    blocks: &[BlockNode],
    ordinal: usize,
) -> Option<&crate::editable::ParagraphNode> {
    let mut seen = 0usize;
    for block in blocks {
        match block {
            BlockNode::Paragraph(p) => {
                seen += 1;
                if seen == ordinal {
                    return Some(p);
                }
            }
            BlockNode::Table(_) => {}
            BlockNode::Opaque(o) => {
                if o.kind != crate::editable::OpaqueKind::Table {
                    return None;
                }
            }
        }
    }
    None
}

fn is_plain_runs_only(children: &[InlineNode]) -> bool {
    let mut has_run = false;
    for child in children {
        match child {
            InlineNode::Run(_) => has_run = true,
            InlineNode::Opaque(o) if o.zero_width => {}
            _ => return false,
        }
    }
    has_run
}

fn unique_match_span(haystack: &str, needle: &str) -> Option<(usize, usize)> {
    let first = haystack.find(needle)?;
    let end = first + needle.len();
    if haystack.get(first + 1..)?.contains(needle) {
        return None;
    }
    Some((first, end))
}

fn is_valid_xml_text(s: &str) -> bool {
    s.chars().all(|c| {
        matches!(
            c,
            '\u{09}' | '\u{0A}' | '\u{0D}' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}'
        )
    })
}

fn is_iso_utc_timestamp(s: &str) -> bool {
    let Ok(
        [
            y0,
            y1,
            y2,
            y3,
            b'-',
            m0,
            m1,
            b'-',
            d0,
            d1,
            b'T',
            h0,
            h1,
            b':',
            n0,
            n1,
            b':',
            s0,
            s1,
            b'Z',
        ],
    ) = <[u8; 20]>::try_from(s.as_bytes())
    else {
        return false;
    };
    [y0, y1, y2, y3, m0, m1, d0, d1, h0, h1, n0, n1, s0, s1]
        .into_iter()
        .all(|b| b.is_ascii_digit())
}
