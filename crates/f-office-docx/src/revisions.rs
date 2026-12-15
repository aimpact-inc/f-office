//! The text of a part with every tracked change accepted, which a target that prints without
//! markup shows (`Markup::PrintsNoMarkup` in `src/quirks.rs`).

use std::collections::HashMap;
use std::ops::Range;

use f_office_units::Length;
use f_office_xml::{Document, NodeId};

use crate::ns::{MC, W};
use crate::params::{MAX_COLLECTED_REVISIONS, TEXT_BUFFER_MARK_LENGTH};
use crate::reader::settings::ReaderSettings;
use crate::text_blocks::{Address, AddressStep, TextBlock};
use crate::text_map::TextMap;

/// How tracked changes and comments are displayed during layout (**Markup mode**).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MarkupMode {
    /// Accepted final text without revision ink, change bars, or comment balloons.
    #[default]
    NoMarkup,
    /// Accepted final text with vertical margin change bars on lines that held tracked changes.
    SimpleMarkup,
    /// Inline tracked insertions and deletions with author colors, margin change bars, comment
    /// anchor highlights, and right-margin markup balloons.
    AllMarkup,
    /// Original document text before tracked changes (insertions removed, deletions restored).
    Original,
}

/// The kind of a tracked change recorded in a DOCX part (ECMA-376 Part 1, 17.13.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RevisionKind {
    /// Inserted inline content (`w:ins`).
    Insert,
    /// Deleted inline content (`w:del`).
    Delete,
    /// Source of moved content (`w:moveFrom`).
    MoveFrom,
    /// Destination of moved content (`w:moveTo`).
    MoveTo,
    /// Deleted paragraph break (`w:pPr/w:rPr/w:del`).
    ParagraphDelete,
    /// Inserted paragraph break (`w:pPr/w:rPr/w:ins`).
    ParagraphInsert,
    /// Inserted table row (`w:trPr/w:ins`).
    RowInsert,
    /// Deleted table row (`w:trPr/w:del`).
    RowDelete,
    /// Recorded formatting or structural property change (`w:*PrChange`, `w:numberingChange`).
    FormatChange,
}

impl RevisionKind {
    /// Canonical kebab-case name of this revision kind (for JSON, CLI, and MCP output).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Insert => "insert",
            Self::Delete => "delete",
            Self::MoveFrom => "move-from",
            Self::MoveTo => "move-to",
            Self::ParagraphDelete => "paragraph-delete",
            Self::ParagraphInsert => "paragraph-insert",
            Self::RowInsert => "row-insert",
            Self::RowDelete => "row-delete",
            Self::FormatChange => "format-change",
        }
    }
}

/// An upright bounding box on one laid-out page, in document lengths.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct PageBox {
    /// Zero-based index of the page.
    pub page: usize,
    /// Left edge of the box on the page.
    pub x: Length,
    /// Top edge of the box on the page.
    pub y: Length,
    /// Width of the box.
    pub width: Length,
    /// Height of the box.
    pub height: Length,
}

impl PageBox {
    /// Creates a page box at `(x, y)` of size `(width, height)` on `page`.
    #[must_use]
    pub const fn new(page: usize, x: Length, y: Length, width: Length, height: Length) -> Self {
        Self {
            page,
            x,
            y,
            width,
            height,
        }
    }
}

/// A tracked revision collected from a DOCX document, resolved to its block address and laid-out
/// page boxes where visible.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Revision {
    /// Revision identifier (`w:id`).
    pub id: String,
    /// What kind of tracked change this revision represents.
    pub kind: RevisionKind,
    /// Author recorded on `w:author`.
    pub author: String,
    /// Timestamp recorded on `w:date`, if present.
    pub date: Option<String>,
    /// Block address in the body, if the revision belongs to a body paragraph or table row.
    pub address: Option<Address>,
    /// Plain text inserted, deleted, or affected.
    pub text: String,
    /// Bounding boxes on laid-out pages (empty when hidden under the active markup mode).
    pub boxes: Vec<PageBox>,
}

/// A revision collected from the XML tree before tracked changes are projected for layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RawRevision {
    pub(crate) id: String,
    pub(crate) kind: RevisionKind,
    pub(crate) author: String,
    pub(crate) date: Option<String>,
    pub(crate) text: String,
    /// Source byte span of the enclosing paragraph (`w:p`), when the revision lies inside one.
    pub(crate) paragraph_span: Option<Range<usize>>,
    /// Source byte span of the enclosing table row (`w:tr`), for row-level revisions.
    pub(crate) row_span: Option<Range<usize>>,
}

/// The elements of a tracked change: the marks of inserted, deleted and moved content and of
/// the custom XML ranges of such changes, the records of earlier properties and the marks of
/// inserted, deleted and merged cells. A main part that holds one is read as one tree, in which
/// the changes resolve.
pub(crate) const TRACKED: [&str; 20] = [
    "ins",
    "del",
    "moveFrom",
    "moveTo",
    "customXmlInsRangeStart",
    "customXmlDelRangeStart",
    "customXmlMoveFromRangeStart",
    "customXmlMoveToRangeStart",
    "rPrChange",
    "pPrChange",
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
];

/// Property-change elements that represent formatting or structural revision history.
const FORMAT_CHANGES: [&str; 9] = [
    "pPrChange",
    "rPrChange",
    "sectPrChange",
    "tblPrChange",
    "tblPrExChange",
    "tblGridChange",
    "trPrChange",
    "tcPrChange",
    "numberingChange",
];

/// Walks `doc` below `root` before revision projection and collects every tracked change in
/// document order, capped at `MAX_COLLECTED_REVISIONS`.
pub(crate) fn collect(doc: &Document, root: NodeId) -> Vec<RawRevision> {
    let mut out = Vec::new();
    collect_below(doc, root, None, None, &mut out);
    out
}

fn collect_below(
    doc: &Document,
    node: NodeId,
    enclosing_p: Option<&Range<usize>>,
    enclosing_tr: Option<&Range<usize>>,
    out: &mut Vec<RawRevision>,
) {
    for child in doc.child_elements(node) {
        if out.len() >= MAX_COLLECTED_REVISIONS {
            return;
        }
        let own_p = doc
            .is(child, W, "p")
            .then(|| doc.span(child).ok())
            .flatten();
        let own_tr = doc
            .is(child, W, "tr")
            .then(|| doc.span(child).ok())
            .flatten();
        let next_p = own_p.as_ref().or(enclosing_p);
        let next_tr = own_tr.as_ref().or(enclosing_tr);
        if let Some(kind) = classify_revision(doc, node, child) {
            out.push(make_raw_revision(doc, child, kind, next_p, next_tr));
        }
        collect_below(doc, child, next_p, next_tr, out);
    }
}

/// Returns the [`RevisionKind`] of `child` under `parent` if it is a WordprocessingML revision.
fn classify_revision(doc: &Document, parent: NodeId, child: NodeId) -> Option<RevisionKind> {
    let elem = doc.element(child)?;
    let ns = elem.name.namespace?;
    if doc.namespace_uri(ns) != W {
        return None;
    }
    let in_row_props = doc.is(parent, W, "trPr");
    let in_run_props = doc.is(parent, W, "rPr");
    match (elem.name.local, in_row_props, in_run_props) {
        ("ins", true, _) => Some(RevisionKind::RowInsert),
        ("del", true, _) => Some(RevisionKind::RowDelete),
        ("ins", false, true) => Some(RevisionKind::ParagraphInsert),
        ("del", false, true) => Some(RevisionKind::ParagraphDelete),
        ("ins", false, false) => Some(RevisionKind::Insert),
        ("del", false, false) => Some(RevisionKind::Delete),
        ("moveFrom", _, _) => Some(RevisionKind::MoveFrom),
        ("moveTo", _, _) => Some(RevisionKind::MoveTo),
        (local, _, _) if FORMAT_CHANGES.contains(&local) => Some(RevisionKind::FormatChange),
        _ => None,
    }
}

fn make_raw_revision(
    doc: &Document,
    child: NodeId,
    kind: RevisionKind,
    enclosing_p: Option<&Range<usize>>,
    enclosing_tr: Option<&Range<usize>>,
) -> RawRevision {
    let id = doc.attribute(child, Some(W), "id").unwrap_or("").to_owned();
    let author = doc
        .attribute(child, Some(W), "author")
        .unwrap_or("")
        .to_owned();
    let date = doc.attribute(child, Some(W), "date").map(str::to_owned);
    let text = match kind {
        RevisionKind::Insert
        | RevisionKind::Delete
        | RevisionKind::MoveFrom
        | RevisionKind::MoveTo => collect_plain_text(doc, child),
        RevisionKind::RowInsert
        | RevisionKind::RowDelete
        | RevisionKind::ParagraphDelete
        | RevisionKind::ParagraphInsert
        | RevisionKind::FormatChange => String::new(),
    };
    RawRevision {
        id,
        kind,
        author,
        date,
        text,
        paragraph_span: enclosing_p.cloned(),
        row_span: matches!(kind, RevisionKind::RowInsert | RevisionKind::RowDelete)
            .then(|| enclosing_tr.cloned())
            .flatten(),
    }
}

/// Extracts plain text inside a revision element (`w:t`, `w:delText`, `w:tab`, `w:br`, `w:cr`).
fn collect_plain_text(doc: &Document, root: NodeId) -> String {
    let mut text = String::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if doc.is(node, W, "t") || doc.is(node, W, "delText") {
            text.push_str(&doc.text_content(node));
            continue;
        }
        if doc.is(node, W, "tab") || doc.is(node, W, "ptab") {
            text.push('\t');
            continue;
        }
        if doc.is(node, W, "br") || doc.is(node, W, "cr") {
            text.push('\n');
            continue;
        }
        if doc.is(node, W, "rPr") || doc.is(node, W, "pPr") {
            continue;
        }
        let children: Vec<NodeId> = doc.child_elements(node).collect();
        stack.extend(children.into_iter().rev());
    }
    text
}

/// Resolves collected [`RawRevision`] records against laid-out `text_blocks` and `text_map` to
/// populate block addresses and page bounding boxes according to `markup_mode`.
pub(crate) fn resolve(
    raw: Vec<RawRevision>,
    text_blocks: &[TextBlock],
    text_map: &TextMap,
    markup_mode: MarkupMode,
) -> Vec<Revision> {
    if raw.is_empty() {
        return Vec::new();
    }
    let mut by_para_span: HashMap<(usize, usize), Address> = HashMap::new();
    let mut by_row_span: HashMap<(usize, usize), Address> = HashMap::new();
    for block in text_blocks {
        if let Some(span) = &block.source {
            by_para_span.insert((span.start, span.end), block.address.clone());
        }
        for (row_idx, row_span) in block.row_sources.iter().enumerate() {
            if let Some(span) = row_span
                && let Some(num) = std::num::NonZeroUsize::new(row_idx + 1)
            {
                by_row_span.insert(
                    (span.start, span.end),
                    block.address.then(AddressStep::Row(num)),
                );
            }
        }
    }
    let mut box_index = text_map.address_box_index();
    raw.into_iter()
        .map(|rev| {
            let address = rev
                .row_span
                .as_ref()
                .and_then(|s| by_row_span.get(&(s.start, s.end)).cloned())
                .or_else(|| {
                    rev.paragraph_span
                        .as_ref()
                        .and_then(|s| by_para_span.get(&(s.start, s.end)).cloned())
                });
            let visible = revision_visible(rev.kind, markup_mode);
            let boxes = if visible {
                address.as_ref().map_or_else(Vec::new, |addr| {
                    let needle = (!rev.text.is_empty()).then_some(rev.text.as_str());
                    box_index.boxes(addr, needle)
                })
            } else {
                Vec::new()
            };
            Revision {
                id: rev.id,
                kind: rev.kind,
                author: rev.author,
                date: rev.date,
                address,
                text: rev.text,
                boxes,
            }
        })
        .collect()
}

fn revision_visible(kind: RevisionKind, mode: MarkupMode) -> bool {
    match mode {
        MarkupMode::AllMarkup => true,
        MarkupMode::NoMarkup | MarkupMode::SimpleMarkup => !matches!(
            kind,
            RevisionKind::Delete | RevisionKind::MoveFrom | RevisionKind::RowDelete
        ),
        MarkupMode::Original => !matches!(
            kind,
            RevisionKind::Insert
                | RevisionKind::MoveTo
                | RevisionKind::RowInsert
                | RevisionKind::ParagraphInsert
        ),
    }
}

/// Accepts tracked changes for [`MarkupMode::SimpleMarkup`], leaving a `NOTE:simple_changed`
/// marker on every surviving paragraph whose subtree held any tracked change so margin change
/// bars render beside edited lines without inline revision ink.
pub(crate) fn accept_simple(
    doc: &mut Document,
    settings: ReaderSettings,
    waiting: WaitingDeletion,
) {
    doc.strip_namespace_attributes(crate::ns::NOTE);
    let Ok(root) = doc.root() else {
        return;
    };
    let mut changed_paras = Vec::new();
    collect_changed_paragraphs(doc, root, None, &mut changed_paras);
    accept_from(doc, settings, waiting);
    for para in changed_paras {
        doc.set_attribute(para, Some(crate::ns::NOTE), "simple_changed", "1");
    }
}

fn collect_changed_paragraphs(
    doc: &Document,
    node: NodeId,
    enclosing_p: Option<NodeId>,
    out: &mut Vec<NodeId>,
) {
    let current_p = if doc.is(node, W, "p") {
        Some(node)
    } else {
        enclosing_p
    };
    for child in doc.child_elements(node) {
        if classify_revision(doc, node, child).is_some()
            && let Some(p) = current_p
            && !out.contains(&p)
        {
            out.push(p);
        }
        collect_changed_paragraphs(doc, child, current_p, out);
    }
}

/// Rejects every tracked change of a part for [`MarkupMode::Original`]: removes inserted and
/// moved-in content (including inserted paragraphs and table rows), restores deleted and
/// moved-away runs and paragraph breaks, and restores saved property-change snapshots.
pub(crate) fn reject(doc: &mut Document) {
    doc.strip_namespace_attributes(crate::ns::NOTE);
    if let Ok(root) = doc.root() {
        reject_below(doc, root);
    }
}

/// Property-change element names paired with their parent property element name.
const PROP_SNAPSHOTS: [(&str, &str); 8] = [
    ("pPrChange", "pPr"),
    ("rPrChange", "rPr"),
    ("sectPrChange", "sectPr"),
    ("tblPrChange", "tblPr"),
    ("tblPrExChange", "tblPrEx"),
    ("tblGridChange", "tblGrid"),
    ("trPrChange", "trPr"),
    ("tcPrChange", "tcPr"),
];

fn reject_below(doc: &mut Document, node: NodeId) {
    if let Some(restored) = restore_prop_snapshot(doc, node) {
        doc.set_children(node, restored);
    }
    let parent_is_props = doc.is(node, W, "rPr") || doc.is(node, W, "trPr");
    let mut kept = Vec::new();
    collect_rejected_children(doc, node, parent_is_props, &mut kept);
    for &child in &kept {
        reject_below(doc, child);
    }
    doc.set_children(node, kept);
}

fn restore_prop_snapshot(doc: &Document, node: NodeId) -> Option<Vec<NodeId>> {
    let (change_local, prop_local) = PROP_SNAPSHOTS
        .iter()
        .find(|(_, prop)| doc.is(node, W, prop))?;
    let change = doc.child(node, W, change_local)?;
    let snapshot = doc.child(change, W, prop_local)?;
    Some(doc.children(snapshot).to_vec())
}

fn collect_rejected_children(
    doc: &Document,
    node: NodeId,
    parent_is_props: bool,
    out: &mut Vec<NodeId>,
) {
    for &child in doc.children(node) {
        match reject_role(doc, child, parent_is_props) {
            Role::Removed => {}
            Role::Unwrapped => collect_rejected_children(doc, child, false, out),
            Role::Kept => out.push(child),
        }
    }
}

fn reject_role(doc: &Document, node: NodeId, parent_is_props: bool) -> Role {
    let Some(element) = doc.element(node) else {
        return Role::Kept;
    };
    let in_w = element
        .name
        .namespace
        .is_some_and(|ns| doc.namespace_uri(ns) == W);
    if !in_w {
        return Role::Kept;
    }
    let local = element.name.local;
    match local {
        _ if is_insertion_element(local) => Role::Removed,
        "tr" if marked(doc, node, "trPr", &["ins", "moveTo"]) => Role::Removed,
        "p" if mark_inserted(doc, node) => Role::Removed,
        _ if REMOVED.contains(&local) => {
            if parent_is_props {
                Role::Removed
            } else {
                Role::Unwrapped
            }
        }
        _ if RECORDS.contains(&local) => Role::Removed,
        _ => Role::Kept,
    }
}

fn mark_inserted(doc: &Document, paragraph: NodeId) -> bool {
    doc.is(paragraph, W, "p")
        && doc
            .child(paragraph, W, "pPr")
            .is_some_and(|ppr| marked(doc, ppr, "rPr", &["ins", "moveTo"]))
}

/// Accepts every tracked change of a part (ECMA-376 Part 1, 17.13.5) as a target that prints
/// without markup shows it. Deleted and moved-away content goes, inserted and moved-in content
/// stays as plain content, a paragraph whose mark is deleted or moved away joins the next
/// paragraph, deleted table rows go, a table whose rows all go keeps no height, deleted cells
/// stay with their content, and the records of
/// earlier properties go, so that nothing in the part reads as a change. The insertions that
/// the reader's `settings` make one revision keep one number on their runs, and the deleted
/// runs leave their characters with a comment's reference counted as the settings say. In a
/// part that is a window of a larger part, such as some children of a body, the deleted
/// characters `waiting` wait for the first run.
pub(crate) fn accept_from(doc: &mut Document, settings: ReaderSettings, waiting: WaitingDeletion) {
    doc.strip_namespace_attributes(crate::ns::NOTE);
    if let Ok(root) = doc.root() {
        note_inserted_runs(doc, root, settings);
        note_deleted_characters(doc, root, settings, waiting);
        accept_below(doc, root, false);
    }
}

/// [`accept_from`] in a whole part.
#[cfg(test)]
pub(crate) fn accept(doc: &mut Document, settings: ReaderSettings) {
    accept_from(doc, settings, WaitingDeletion::default());
}

/// The deleted characters that wait, in the walk of [`accept_from`] in document order, for the next
/// run to take them, and whether deleted runs held them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WaitingDeletion {
    characters: usize,
    after_runs: bool,
}

/// Leaves on the first run after each deleted run, and after each deleted paragraph mark, the
/// characters that they held, which stay in Word's text buffers once the changes are accepted:
/// a deleted run's characters as the same run counts live, and a mark for a deleted paragraph
/// mark. The walk goes in
/// document order from the characters `waiting` and leaves out deleted rows. A run after
/// deleted runs is also marked as one, at which a target's writer can start a text object.
fn note_deleted_characters(
    doc: &mut Document,
    root: NodeId,
    settings: ReaderSettings,
    waiting: WaitingDeletion,
) {
    let mut found = Vec::new();
    walk_deletions(doc, root, settings, (waiting, &mut found));
    for (run, characters, after_runs) in found {
        doc.set_attribute(
            run,
            Some(crate::ns::NOTE),
            "buffered",
            &characters.to_string(),
        );
        if after_runs {
            doc.set_attribute(run, Some(crate::ns::NOTE), "removed", "1");
        }
    }
}

/// The deleted characters that wait for a run after `node`, an element of a part with its
/// tracked changes, when `waiting` wait before it, as [`accept_from`] walks the part.
pub(crate) fn deletion_after(
    doc: &Document,
    node: NodeId,
    settings: ReaderSettings,
    waiting: WaitingDeletion,
) -> WaitingDeletion {
    walk_deletions(doc, node, settings, (waiting, &mut Vec::new()))
}

/// Walks `root` and what it holds in document order from the characters `waiting`, as
/// [`note_deleted_characters`] says, and adds to `found` each run that takes characters, with
/// them and whether deleted runs held them; gives the characters that wait after `root`.
fn walk_deletions(
    doc: &Document,
    root: NodeId,
    settings: ReaderSettings,
    (mut waiting, found): (WaitingDeletion, &mut Vec<(NodeId, usize, bool)>),
) -> WaitingDeletion {
    // `None` stands where a deleted paragraph mark ends its paragraph.
    let mut stack = vec![Some(root)];
    while let Some(item) = stack.pop() {
        let Some(node) = item else {
            waiting.characters += TEXT_BUFFER_MARK_LENGTH;
            continue;
        };
        if REMOVED.iter().any(|name| doc.is(node, W, name)) && doc.child(node, W, "r").is_some() {
            waiting.characters += deleted_characters(doc, node, settings);
            waiting.after_runs = true;
            continue;
        }
        if doc.is(node, W, "tr") && marked(doc, node, "trPr", &REMOVED) {
            continue;
        }
        if doc.is(node, W, "r") && waiting.characters > 0 {
            let taken = std::mem::take(&mut waiting);
            found.push((node, taken.characters, taken.after_runs));
        }
        if mark_removed(doc, node) {
            stack.push(None);
        }
        let children: Vec<NodeId> = doc.child_elements(node).collect();
        stack.extend(children.into_iter().rev().map(Some));
    }
    waiting
}

/// The characters that the runs below `node` hold in Word's text, which a deleted run counts
/// as the same run counts live.
fn deleted_characters(doc: &Document, node: NodeId, settings: ReaderSettings) -> usize {
    doc.child_elements(node)
        .map(|child| {
            if doc.is(child, W, "r") {
                run_characters(doc, child, settings)
            } else {
                deleted_characters(doc, child, settings)
            }
        })
        .sum()
}

/// The children of a run that the body reader reads as one mark of content each, such as a
/// tab, a break, a field's mark, a note's reference or own mark, a separator or a drawing.
const RUN_MARKS: [&str; 18] = [
    "tab",
    "ptab",
    "cr",
    "br",
    "noBreakHyphen",
    "softHyphen",
    "sym",
    "fldChar",
    "footnoteReference",
    "footnoteRef",
    "endnoteReference",
    "endnoteRef",
    "annotationRef",
    "separator",
    "continuationSeparator",
    "drawing",
    "pict",
    "object",
];

/// The characters of the children of the run, or of the branch of alternate content, `node`
/// in Word's text, as the body reader reads them: the letters of text and field codes, a mark
/// of [`TEXT_BUFFER_MARK_LENGTH`] for each of [`RUN_MARKS`], a comment's reference as
/// the reader's `settings` say, only the branch of alternate content that the reader shows
/// (`body::alternate_branch`), and nothing for a child that the reader leaves out.
fn run_characters(doc: &Document, node: NodeId, settings: ReaderSettings) -> usize {
    doc.child_elements(node)
        .map(|child| {
            let local = doc.element(child).map_or("", |e| e.name.local);
            match local {
                "AlternateContent" if doc.is(child, MC, "AlternateContent") => {
                    crate::body::alternate_branch(doc, child)
                        .map_or(0, |branch| run_characters(doc, branch, settings))
                }
                "t" | "delText" | "instrText" | "delInstrText" => {
                    crate::buffers::characters(&doc.text_content(child))
                }
                "commentReference" => settings.comment_anchor_length(),
                _ if RUN_MARKS.contains(&local) => TEXT_BUFFER_MARK_LENGTH,
                _ => 0,
            }
        })
        .sum()
}

/// Leaves on each run of an insertion, or of moved-in content, a number of its revision, which
/// the runs keep as a revision of their own once the change is accepted: Word starts a text
/// object where such a revision begins or ends, and keeps adjacent insertions of one revision in
/// one object. The reader's `settings` say which insertions are one revision: those of one
/// author, or of one author and minute.
fn note_inserted_runs(doc: &mut Document, root: NodeId, settings: ReaderSettings) {
    // Each revision gets a number, in the order the walk meets it.
    let mut revisions: HashMap<(&str, Option<&str>), u32> = HashMap::new();
    let mut found = Vec::new();
    let mut stack = vec![(root, None::<u32>)];
    while let Some((node, change)) = stack.pop() {
        let change = if doc.is(node, W, "ins") || doc.is(node, W, "moveTo") {
            let author = doc.attribute(node, Some(W), "author").unwrap_or("");
            let date = doc.attribute(node, Some(W), "date");
            let number = u32::try_from(revisions.len() + 1).unwrap_or(u32::MAX);
            Some(
                *revisions
                    .entry(settings.revision_key(author, date))
                    .or_insert(number),
            )
        } else {
            change
        };
        if let (true, Some(number)) = (doc.is(node, W, "r"), change) {
            found.push((node, number));
        }
        stack.extend(doc.child_elements(node).map(|child| (child, change)));
    }
    for (run, number) in found {
        doc.set_attribute(run, Some(crate::ns::NOTE), "change", &number.to_string());
    }
}

/// What accepting the changes does to one node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    /// The node stays.
    Kept,
    /// The node goes with all it holds.
    Removed,
    /// The node goes and its children take its place.
    Unwrapped,
}

/// The elements of a tracked change that take away what they hold: a deletion (`w:del`) and
/// the place that moved content leaves (`w:moveFrom`), as runs and as the marks of paragraphs
/// and rows (ECMA-376 Part 1, 17.13.5).
pub(crate) const REMOVED: [&str; 2] = ["del", "moveFrom"];

/// The records of earlier properties, and the marks of inserted, deleted or merged cells, which
/// go. A deleted cell stays with what it holds.
const RECORDS: [&str; 12] = [
    "rPrChange",
    "pPrChange",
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
];

/// The elements that hold the blocks of a story, between which a paragraph whose mark is
/// deleted can join the next one. Other elements between two paragraphs, such as the marks of
/// bookmarks and comment ranges, do not stop the join.
const BLOCKS: [&str; 6] = ["p", "tbl", "sdt", "customXml", "sectPr", "altChunk"];

/// Whether a node is one of the [`BLOCKS`].
pub(crate) fn is_block(doc: &Document, node: NodeId) -> bool {
    BLOCKS.iter().any(|name| doc.is(node, W, name))
}

/// Whether `local` is a WordprocessingML insertion wrapper (`w:ins` or `w:moveTo`).
pub(crate) fn is_insertion_element(local: &str) -> bool {
    matches!(local, "ins" | "moveTo")
}

fn role(doc: &Document, node: NodeId) -> Role {
    let Some(element) = doc.element(node) else {
        return Role::Kept;
    };
    let in_w = element
        .name
        .namespace
        .is_some_and(|ns| doc.namespace_uri(ns) == W);
    if !in_w {
        return Role::Kept;
    }
    let local = element.name.local;
    match local {
        // A deleted run or paragraph mark, and the mark of a deleted row.
        _ if REMOVED.contains(&local) => Role::Removed,
        // An inserted run stays as a plain run; an empty mark of an insertion goes.
        _ if is_insertion_element(local) => Role::Unwrapped,
        "tr" if marked(doc, node, "trPr", &REMOVED) => Role::Removed,
        _ if RECORDS.contains(&local) => Role::Removed,
        _ => Role::Kept,
    }
}

/// Whether the properties `props` of a node hold one of the marks `marks`.
fn marked(doc: &Document, node: NodeId, props: &str, marks: &[&str]) -> bool {
    doc.child(node, W, props).is_some_and(|props| {
        doc.child_elements(props)
            .any(|mark| marks.iter().any(|name| doc.is(mark, W, name)))
    })
}

/// Whether the mark of a paragraph is deleted or moved away (`w:pPr/w:rPr/w:del`).
fn mark_removed(doc: &Document, paragraph: NodeId) -> bool {
    doc.is(paragraph, W, "p")
        && doc
            .child(paragraph, W, "pPr")
            .is_some_and(|ppr| marked(doc, ppr, "rPr", &REMOVED))
}

/// Whether `node` is paragraph metadata that does not occupy CP 0 in Word's character stream.
pub(crate) fn is_paragraph_meta(doc: &Document, node: NodeId) -> bool {
    doc.element(node).is_some_and(|e| {
        doc.is(node, W, e.name.local)
            && matches!(
                e.name.local,
                "pPr"
                    | "bookmarkStart"
                    | "bookmarkEnd"
                    | "commentRangeStart"
                    | "commentRangeEnd"
                    | "proofErr"
                    | "permStart"
                    | "permEnd"
                    | "moveFromRangeStart"
                    | "moveFromRangeEnd"
                    | "moveToRangeStart"
                    | "moveToRangeEnd"
            )
    })
}

/// Finds the first deleted `<w:r>` inside `node` (`w:del` / `w:moveFrom`) that occupies CP 0,
/// returning `(run_node, include_spacing)` (`false` for `fSpec` special items).
pub(crate) fn first_deleted_cp_run(doc: &Document, node: NodeId) -> Option<(NodeId, bool)> {
    for child in doc.child_elements(node) {
        if doc.is(child, W, "r") {
            for item in doc.child_elements(child) {
                let Some(elem) = doc.element(item) else {
                    continue;
                };
                if !doc.is(item, W, elem.name.local) {
                    return Some((child, false));
                }
                if elem.name.local == "rPr" {
                    continue;
                }
                if crate::body::is_run_text(elem.name.local) {
                    if !doc.text_content(item).is_empty() {
                        return Some((child, true));
                    }
                    continue;
                }
                return Some((
                    child,
                    matches!(
                        elem.name.local,
                        "tab" | "br" | "cr" | "noBreakHyphen" | "softHyphen"
                    ),
                ));
            }
        } else if let Some(found) = first_deleted_cp_run(doc, child) {
            return Some(found);
        }
    }
    None
}

/// The children of `node` that stay, in order, each with whether it is a paragraph whose mark
/// goes. The children of an unwrapped node take its place. Inside a kept table cell (`in_cell`),
/// deleted run wrappers (`w:del`/`w:moveFrom` holding `w:r`) are recorded in `autofit_dels` so
/// Word-faithful table autofit can still measure their column-width contribution while rendering
/// ignores them. Outside cells, a paragraph's leading deleted run wrapper is recorded in
/// `indent_dels` so `<w:ind>` `*Chars` indents still resolve CP 0 against its `w:rPr`.
fn kept_children(
    doc: &Document,
    node: NodeId,
    in_cell: bool,
    seen_cp: &mut bool,
    out: &mut Vec<(NodeId, bool)>,
    autofit_dels: &mut Vec<NodeId>,
    indent_dels: &mut Vec<(NodeId, NodeId, bool)>,
) {
    let in_para = doc.is(node, W, "p");
    for &child in doc.children(node) {
        match role(doc, child) {
            Role::Removed => {
                if REMOVED.iter().any(|name| doc.is(child, W, name))
                    && doc.child(child, W, "r").is_some()
                {
                    if in_cell {
                        autofit_dels.push(child);
                        out.push((child, false));
                        *seen_cp = true;
                    } else if in_para
                        && !*seen_cp
                        && let Some((del_run, include_spacing)) = first_deleted_cp_run(doc, child)
                    {
                        indent_dels.push((child, del_run, include_spacing));
                        out.push((child, false));
                        *seen_cp = true;
                    }
                }
            }
            Role::Unwrapped => {
                kept_children(doc, child, in_cell, seen_cp, out, autofit_dels, indent_dels);
            }
            Role::Kept => {
                if in_para && !is_paragraph_meta(doc, child) && doc.element(child).is_some() {
                    *seen_cp = true;
                }
                out.push((child, mark_removed(doc, child)));
            }
        }
    }
}

fn mark_preserved_deletions(
    doc: &mut Document,
    autofit_dels: &[NodeId],
    indent_dels: &[(NodeId, NodeId, bool)],
) {
    for &del in autofit_dels {
        doc.set_attribute(del, Some(crate::ns::NOTE), "autofit_del", "1");
    }
    for &(del, del_run, include_spacing) in indent_dels {
        let mode = if include_spacing { "text" } else { "special" };
        doc.set_attribute(del, Some(crate::ns::NOTE), "indent_del", mode);
        let rpr: Vec<NodeId> = doc.child(del_run, W, "rPr").into_iter().collect();
        doc.set_children(del_run, rpr);
        doc.set_children(del, vec![del_run]);
    }
}

fn accept_below(doc: &mut Document, node: NodeId, in_cell: bool) {
    let child_in_cell = if doc.is(node, W, "tc") {
        true
    } else if doc.is(node, W, "tbl") {
        false
    } else {
        in_cell
    };
    let mut kept = Vec::new();
    let mut autofit_dels = Vec::new();
    let mut indent_dels = Vec::new();
    let mut seen_cp = false;
    kept_children(
        doc,
        node,
        child_in_cell,
        &mut seen_cp,
        &mut kept,
        &mut autofit_dels,
        &mut indent_dels,
    );
    mark_preserved_deletions(doc, &autofit_dels, &indent_dels);
    let marks: Vec<(NodeId, NodeId)> = kept
        .iter()
        .filter_map(|&(child, _)| Some((child, mark_in_deleted_rows(doc, child)?)))
        .collect();
    for &child in kept
        .iter()
        .map(|(child, _)| child)
        .chain(marks.iter().map(|(_, p)| p))
    {
        if autofit_dels.contains(&child) || indent_dels.iter().any(|&(d, _, _)| d == child) {
            continue;
        }
        accept_below(doc, child, child_in_cell);
    }
    let children = join_paragraphs(doc, &kept, &marks);
    // A table whose rows all go leaves an empty table with no height, which keeps the space
    // after of the paragraph before it and the space before of the paragraph after it apart,
    // as a table does.
    for &child in &children {
        if doc.is(child, W, "tbl") && !holds_row(doc, child) {
            doc.set_children(child, Vec::new());
        }
    }
    doc.set_children(node, children);
}

/// Whether a table, or an element that wraps rows in it, holds a row: as its child, or inside
/// content controls, custom XML or alternate content.
fn holds_row(doc: &Document, node: NodeId) -> bool {
    doc.child_elements(node).any(|child| {
        doc.is(child, W, "tr")
            || ["sdt", "sdtContent", "customXml"]
                .iter()
                .any(|name| doc.is(child, W, name))
                && holds_row(doc, child)
            || ["AlternateContent", "Choice", "Fallback"]
                .iter()
                .any(|name| doc.is(child, MC, name))
                && holds_row(doc, child)
    })
}

/// Whether a node holds a run with more than its properties and the mark of a page break that
/// Word last drew.
fn holds_content(doc: &Document, node: NodeId) -> bool {
    if doc
        .attribute(node, Some(crate::ns::NOTE), "autofit_del")
        .is_some()
        || doc
            .attribute(node, Some(crate::ns::NOTE), "indent_del")
            .is_some()
    {
        return false;
    }
    if doc.is(node, W, "r") {
        return doc
            .child_elements(node)
            .any(|child| !doc.is(child, W, "rPr") && !doc.is(child, W, "lastRenderedPageBreak"));
    }
    doc.child_elements(node)
        .any(|child| holds_content(doc, child))
}

/// The first paragraph in the cells of a table's deleted rows whose own mark is not deleted.
fn mark_in_deleted_rows(doc: &Document, table: NodeId) -> Option<NodeId> {
    let cells = |row: NodeId| doc.child_elements(row).filter(|&c| doc.is(c, W, "tc"));
    doc.is(table, W, "tbl")
        .then(|| doc.child_elements(table))?
        .filter(|&row| doc.is(row, W, "tr") && role(doc, row) == Role::Removed)
        .flat_map(cells)
        .flat_map(|cell| doc.child_elements(cell))
        .find(|&paragraph| doc.is(paragraph, W, "p") && !mark_removed(doc, paragraph))
}

/// The properties of the next paragraph mark that stays among `blocks`, which start with a
/// table: in the first cell of the first table whose rows do not all go, or, in a table whose
/// rows all go, the first paragraph of its deleted rows whose mark is not deleted (`marks`, from
/// [`mark_in_deleted_rows`]); after tables whose rows and marks all go, the next paragraph.
/// Another block, such as a content control, has none.
fn next_properties(
    doc: &Document,
    blocks: impl Iterator<Item = NodeId>,
    marks: &[(NodeId, NodeId)],
) -> Option<NodeId> {
    let mark = |table: NodeId| marks.iter().find(|&&(t, _)| t == table).map(|&(_, p)| p);
    let paragraph = blocks
        .filter(|&block| is_block(doc, block))
        .find_map(|block| {
            if !doc.is(block, W, "tbl") {
                return Some(Some(block));
            }
            match doc.child(block, W, "tr") {
                Some(row) => Some(doc.child(row, W, "tc").and_then(|c| doc.child(c, W, "p"))),
                None => mark(block).map(Some),
            }
        })??;
    doc.is(paragraph, W, "p")
        .then(|| doc.child(paragraph, W, "pPr"))
        .flatten()
}

/// Keeps the content of a paragraph whose mark goes before a table, with the properties `props`
/// of the next paragraph that stays ([`next_properties`]) in place of its own, as a joined
/// paragraph takes those of the next paragraph, and returns whether anything is left in it; a
/// paragraph with nothing left goes. It takes no section break from them, as the paragraph whose
/// properties it takes keeps its own.
fn keep_before_table(doc: &mut Document, paragraph: NodeId, props: Option<NodeId>) -> bool {
    let own: Vec<NodeId> = doc
        .children(paragraph)
        .iter()
        .copied()
        .filter(|&child| !doc.is(child, W, "pPr"))
        .collect();
    let stays = own.iter().any(|&child| holds_content(doc, child));
    if stays {
        let mut content = Vec::new();
        if let (Some(own_props), Some(props)) = (doc.child(paragraph, W, "pPr"), props) {
            let taken = doc
                .children(props)
                .iter()
                .copied()
                .filter(|&child| !doc.is(child, W, "sectPr"))
                .collect();
            doc.set_children(own_props, taken);
            content.push(own_props);
        }
        content.extend(own);
        doc.set_children(paragraph, content);
    }
    stays
}

/// Joins each paragraph whose mark goes to the next paragraph, when the next block is one: the
/// content of both is the joined paragraph's, with the properties of the next one, whose mark
/// stays. Before a table, whether or not its rows go, such a paragraph does not join: it keeps
/// its content with the properties of the next paragraph that stays, or goes when nothing is
/// left in it ([`keep_before_table`]). A paragraph at the end of its story keeps its mark.
///
/// The walk goes back from the last child and keeps the place of the next block that stays, so
/// that no child is read again for each paragraph before it, and it gathers the paragraphs that
/// join one paragraph, so that the joined children are built once for a chain of any length.
fn join_paragraphs(
    doc: &mut Document,
    kept: &[(NodeId, bool)],
    marks: &[(NodeId, NodeId)],
) -> Vec<NodeId> {
    let mut children: Vec<Option<NodeId>> = kept.iter().map(|&(child, _)| Some(child)).collect();
    // The place of the next block that stays, and the paragraphs that join it, the last first.
    let mut next: Option<usize> = None;
    let mut joining: Vec<NodeId> = Vec::new();
    for (index, &(child, joins)) in kept.iter().enumerate().rev() {
        // The children from the next block that stays on: those between are no blocks.
        let later = next.and_then(|at| children.get(at..)).unwrap_or_default();
        let fate = if joins {
            fate(doc, child, later, marks)
        } else {
            Fate::Stays
        };
        match fate {
            Fate::Joins => joining.push(child),
            Fate::Goes => {}
            Fate::Stays if is_block(doc, child) => {
                join(doc, next.and_then(|at| kept.get(at)), &mut joining);
                next = Some(index);
                continue;
            }
            Fate::Stays => continue,
        }
        if let Some(slot) = children.get_mut(index) {
            *slot = None;
        }
    }
    join(doc, next.and_then(|at| kept.get(at)), &mut joining);
    children.into_iter().flatten().collect()
}

/// What becomes of a paragraph whose mark goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    /// It stays, before a table with the properties of the next paragraph that stays, or with
    /// its own mark before another block or at the end of its story.
    Stays,
    /// It goes before a table, with nothing left in it.
    Goes,
    /// It joins the next paragraph.
    Joins,
}

/// The fate of the paragraph `paragraph` whose mark goes, before the children `later`, which
/// start with the next block that stays; before a table, it keeps what it holds with the
/// properties of the next paragraph that stays ([`keep_before_table`]).
fn fate(
    doc: &mut Document,
    paragraph: NodeId,
    later: &[Option<NodeId>],
    marks: &[(NodeId, NodeId)],
) -> Fate {
    let Some(&Some(block)) = later.first() else {
        return Fate::Stays;
    };
    count_join_steps(1);
    if doc.is(block, W, "p") {
        return Fate::Joins;
    }
    if !doc.is(block, W, "tbl") {
        return Fate::Stays;
    }
    let blocks = later
        .iter()
        .flatten()
        .copied()
        .inspect(|_| count_join_steps(1));
    let props = next_properties(doc, blocks, marks);
    if keep_before_table(doc, paragraph, props) {
        Fate::Stays
    } else {
        Fate::Goes
    }
}

/// Gives the paragraph `next` the content of the paragraphs `parts` that join it, given the last
/// first, and empties `parts`: its own properties, then the content of each part in order, then
/// its own content. A paragraph that nothing joins stays as it is.
fn join(doc: &mut Document, next: Option<&(NodeId, bool)>, parts: &mut Vec<NodeId>) {
    let (Some(&(next, _)), false) = (next, parts.is_empty()) else {
        return;
    };
    let is_props = |child: &&NodeId| doc.is(**child, W, "pPr");
    count_join_steps(doc.children(next).len());
    let mut joined: Vec<NodeId> = doc
        .children(next)
        .iter()
        .filter(is_props)
        .copied()
        .collect();
    for &part in parts.iter().rev().chain([&next]) {
        count_join_steps(doc.children(part).len());
        joined.extend(
            doc.children(part)
                .iter()
                .filter(|child| !is_props(child))
                .copied(),
        );
    }
    doc.set_children(next, joined);
    parts.clear();
}

#[cfg(test)]
thread_local! {
    /// The steps of the joins of paragraph marks on this thread: the children that they read
    /// to find the next block or the properties before a table, and the children that they
    /// move into a joined paragraph. A test bounds the work of a join by this count, and not
    /// by a time.
    static JOIN_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts `children` steps of a join of paragraph marks (`JOIN_STEPS`). Only a test build
/// keeps the count.
fn count_join_steps(children: usize) {
    #[cfg(test)]
    JOIN_STEPS.with(|steps| steps.set(steps.get() + children));
    #[cfg(not(test))]
    let _ = children;
}

#[cfg(test)]
mod tests;
