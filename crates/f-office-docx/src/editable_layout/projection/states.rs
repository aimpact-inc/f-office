//! The reading state at each child of a body that the reader reads as a tree (**reading
//! state**): what the reader carries from the children before a child to it. The change
//! projection gives it to the reader when it reads a window of children alone, and checks it
//! after the reading. Two scans of a version of the main part find it, as the reader meets the
//! marks: one of the version with its tracked changes, for the deleted characters that the
//! acceptance of the changes carries from child to child and for the marks that only a reading
//! of the whole body reads, and one of the version as the reader's markup mode shows it, for
//! the comment ranges and the fields.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use f_office_xml::{Document, NodeId, NodeKey, XmlPart};

use crate::body::is_comment_range_mark;
use crate::ns::{self, MC, V, W};
use crate::reader::settings::ReaderSettings;
use crate::revisions::WaitingDeletion;

/// What the reader carries from the children of a body before a child to it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ReadingState {
    /// The comments whose ranges are open, in the order in which they start.
    pub(super) comments: Rc<[String]>,
    /// The complex fields that are open outside text boxes.
    pub(super) fields: usize,
    /// The deleted characters that the acceptance of the tracked changes carries to the next
    /// run.
    pub(super) deleted: WaitingDeletion,
    /// Whether marks of a content control or bookmarks may wait for a block: after a child
    /// that is no block that surely takes them.
    pub(super) waits: bool,
}

/// The reading states where a child of the body starts and ends, and whether the child holds a
/// mark that only a reading of the whole body reads.
#[derive(Clone, Debug, Default)]
pub(super) struct ChildState {
    pub(super) entry: ReadingState,
    pub(super) exit: ReadingState,
    marked: bool,
}

/// What the scan of a version with its tracked changes finds in a child of the body: the deleted
/// characters that wait before it and after it, and whether it holds a mark that only a reading
/// of the whole body reads: a tracked change, a mark or a reference of a comment, or a VML shape
/// type, which the reader looks up wherever it lies.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct RawChild {
    entry: WaitingDeletion,
    exit: WaitingDeletion,
    pub(super) marked: bool,
}

/// What the scan of a version with its tracked changes finds in each child of a body, by its
/// key.
pub(super) type RawChildren = HashMap<NodeKey, RawChild>;

/// The states of the children of a body, with the children in order.
pub(super) type ScannedChildren = Vec<(NodeKey, ChildState)>;

/// Whether the child of a body with a key is a block that surely takes the marks that wait
/// before it for a block.
pub(super) type TakesMarks<'a> = &'a dyn Fn(NodeKey) -> bool;

/// The reading states of the children of a body that the reader reads as a tree, with the
/// children in order and the VML shape types of the part.
#[derive(Debug, Default)]
pub(super) struct ReadingStates {
    order: Vec<NodeKey>,
    by_child: HashMap<NodeKey, ChildState>,
    shape_types: Vec<NodeKey>,
}

impl ReadingStates {
    /// The states of the children `children` of the body `body` of `doc`, a version of the main
    /// part as the reader's markup mode shows it, with what the scan of the version with its
    /// tracked changes found in them `raw`, and with which of them take the marks that wait
    /// for a block `takes`. A child that a paragraph after it took in, as the acceptance of a
    /// deleted paragraph mark joins them, starts and ends where that paragraph starts. `None`
    /// when a comment's range mark stands where the reader does not meet it.
    pub(super) fn of(
        doc: &Document,
        body: NodeId,
        children: &[NodeKey],
        (raw, takes): (&RawChildren, TakesMarks<'_>),
    ) -> Option<Self> {
        let nodes: Vec<NodeId> = doc.child_elements(body).collect();
        let (scanned, _) = scan(doc, (body, &nodes), ReadingState::default(), (raw, takes))?;
        let mut states = Self {
            order: children.to_vec(),
            by_child: scanned.into_iter().collect(),
            shape_types: shape_types(doc, doc.root().ok()?),
        };
        states.fill(raw);
        Some(states)
    }

    /// Gives each child that no scan met, as one that a paragraph after it took in, the state
    /// where the next child starts, with what the scan with its tracked changes found in it.
    fn fill(&mut self, raw: &RawChildren) {
        let mut next = ReadingState::default();
        for key in self.order.iter().rev() {
            if let Some(state) = self.by_child.get(key) {
                next = state.entry.clone();
                continue;
            }
            let found = raw.get(key).copied().unwrap_or_default();
            let state = ChildState {
                entry: ReadingState {
                    deleted: found.entry,
                    ..next.clone()
                },
                exit: ReadingState {
                    deleted: found.exit,
                    ..next.clone()
                },
                marked: found.marked,
            };
            next = state.entry.clone();
            self.by_child.insert(*key, state);
        }
    }

    /// The state of the child `key`.
    pub(super) fn get(&self, key: NodeKey) -> Option<&ChildState> {
        self.by_child.get(&key)
    }

    /// Whether the child `key` has a state: it was a child of the body.
    pub(super) fn knows(&self, key: NodeKey) -> bool {
        self.by_child.contains_key(&key)
    }

    /// The places among the children of the version of the states that lie after the child
    /// `before` and before the child `after`, from the first child and to the last when there
    /// is none; `None` when one of them is no child of that version.
    pub(super) fn between(
        &self,
        before: Option<NodeKey>,
        after: Option<NodeKey>,
    ) -> Option<Range<usize>> {
        let place = |key: NodeKey| self.order.iter().position(|known| *known == key);
        let start = before.map_or(Some(0), |key| place(key).map(|at| at + 1))?;
        let end = after.map_or(Some(self.order.len()), place)?;
        (start <= end).then_some(start..end)
    }

    /// Whether one of the children at the places `places` holds a mark that only a reading of
    /// the whole body reads.
    pub(super) fn marked(&self, places: &Range<usize>) -> bool {
        let children = self.order.get(places.clone()).unwrap_or_default();
        children
            .iter()
            .any(|key| self.by_child.get(key).is_none_or(|state| state.marked))
    }

    /// Puts the children `children`, with their states `scanned`, in place of those at the
    /// places `places`.
    pub(super) fn splice(
        &mut self,
        places: Range<usize>,
        children: &[NodeKey],
        scanned: ScannedChildren,
    ) {
        for key in self.order.splice(places, children.iter().copied()) {
            self.by_child.remove(&key);
        }
        self.by_child.extend(scanned);
    }

    /// The VML shape types of the part, in its order.
    pub(super) fn shape_types(&self) -> &[NodeKey] {
        &self.shape_types
    }
}

/// Scans the children `nodes` of `parent` of `doc`, children of a body as the reader's markup
/// mode shows them, from the state `entry`, with what the scan of them with their tracked
/// changes found `raw` and with which of them take the marks that wait for a block `takes`:
/// the state of each that has a key, and the state after the last. `None` when a comment's
/// range mark stands where the reader does not meet it.
pub(super) fn scan(
    doc: &Document,
    (parent, nodes): (NodeId, &[NodeId]),
    entry: ReadingState,
    (raw, takes): (&RawChildren, TakesMarks<'_>),
) -> Option<(ScannedChildren, ReadingState)> {
    let mut state = entry;
    let mut scanned = Vec::with_capacity(nodes.len());
    for &child in nodes {
        let Some(key) = doc.key(child) else {
            continue;
        };
        let found = raw.get(&key).copied().unwrap_or_default();
        let entry = ReadingState {
            deleted: found.entry,
            ..state.clone()
        };
        state = scan_child(doc, (child, parent), state)?;
        state.deleted = found.exit;
        state.waits = !takes(key);
        let child_state = ChildState {
            entry,
            exit: state.clone(),
            marked: found.marked,
        };
        scanned.push((key, child_state));
    }
    Some((scanned, state))
}

/// What the scan of the children `nodes` of `doc`, children of a body with their tracked
/// changes, finds in each, as the reader whose settings are `settings` accepts the changes, from
/// the deleted characters `waiting` before the first; with the characters that wait after the
/// last. The deleted characters wait only where the reader accepts the changes.
pub(super) fn raw_children(
    doc: &Document,
    nodes: &[NodeId],
    settings: ReaderSettings,
    mut waiting: WaitingDeletion,
) -> (RawChildren, WaitingDeletion) {
    let accepting = settings.accepts_revisions();
    let mut found = RawChildren::with_capacity(nodes.len());
    for &child in nodes {
        let entry = waiting;
        if accepting {
            waiting = crate::revisions::deletion_after(doc, child, settings, entry);
        }
        if let Some(key) = doc.key(child) {
            let raw = RawChild {
                entry,
                exit: waiting,
                marked: holds_marks(doc, child),
            };
            found.insert(key, raw);
        }
    }
    (found, waiting)
}

/// Whether `node` of `doc` or an element in it is a tracked change, a mark or a reference of a
/// comment, or a VML shape type.
fn holds_marks(doc: &Document, node: NodeId) -> bool {
    let mut stack = vec![node];
    while let Some(at) = stack.pop() {
        let tracked = crate::revisions::TRACKED
            .iter()
            .any(|name| doc.is(at, W, name));
        if tracked || is_comment_mark(doc, at) || doc.is(at, V, "shapetype") {
            return true;
        }
        stack.extend(doc.child_elements(at));
    }
    false
}

/// Whether `node` is a mark of a comment's range or a reference of a comment.
fn is_comment_mark(doc: &Document, node: NodeId) -> bool {
    is_comment_range_mark(doc, node) || doc.is(node, W, "commentReference")
}

/// Whether the child `child` of a body of `part` is a paragraph whose mark is deleted or moved
/// away, which the acceptance of the tracked changes joins with the block after it.
pub(super) fn joins_next(part: &XmlPart, child: NodeKey) -> bool {
    let mark = part
        .children(child)
        .find(|node| part.is(*node, W, "pPr"))
        .and_then(|props| part.children(props).find(|node| part.is(*node, W, "rPr")));
    part.is(child, W, "p")
        && mark.is_some_and(|mark| {
            part.children(mark).any(|node| {
                crate::revisions::REMOVED
                    .iter()
                    .any(|name| part.is(node, W, name))
            })
        })
}

/// The elements in which the reader meets the range marks of comments: the elements that
/// hold blocks, paragraphs, the elements that wrap runs, and the branches of alternate
/// content.
const MARK_PLACES: [(&str, &str); 14] = [
    (W, "body"),
    (W, "tc"),
    (W, "sdtContent"),
    (W, "customXml"),
    (W, "txbxContent"),
    (W, "p"),
    (W, "hyperlink"),
    (W, "smartTag"),
    (W, "ins"),
    (W, "del"),
    (W, "moveTo"),
    (W, "moveFrom"),
    (MC, "Choice"),
    (MC, "Fallback"),
];

/// The state after the child `child` of `parent` of `doc`, which starts at `state`: the comment
/// ranges that its marks open and close, and the complex fields that its field characters begin
/// and end outside text boxes, each where the reader meets it, in the branch of alternate
/// content that the reader shows. `None` when a range mark of a comment stands where the reader
/// does not meet it.
fn scan_child(
    doc: &Document,
    (child, parent): (NodeId, NodeId),
    mut state: ReadingState,
) -> Option<ReadingState> {
    let mut comments: Vec<String> = state.comments.to_vec();
    let mut stack = vec![(child, parent, false)];
    while let Some((node, parent, in_text_box)) = stack.pop() {
        if is_comment_range_mark(doc, node) {
            if !MARK_PLACES
                .iter()
                .any(|(space, local)| doc.is(parent, space, local))
            {
                return None;
            }
            range_mark(doc, node, &mut comments);
        } else if doc.is(node, W, "fldChar") && !in_text_box {
            state.fields = field_mark(doc, node, state.fields);
        }
        let in_text_box = in_text_box || ns::is_text_box_content(doc, node);
        let children: Vec<NodeId> = if doc.is(node, MC, "AlternateContent") {
            crate::body::alternate_branch(doc, node)
                .into_iter()
                .collect()
        } else {
            doc.child_elements(node).collect()
        };
        stack.extend(children.into_iter().rev().map(|at| (at, node, in_text_box)));
    }
    state.comments = Rc::from(comments);
    Some(state)
}

/// Opens the range of the comment of the range mark `node` among the open ranges `comments`,
/// or closes it, as the reader does.
fn range_mark(doc: &Document, node: NodeId, comments: &mut Vec<String>) {
    let Some(id) = doc.attribute(node, Some(W), "id") else {
        return;
    };
    if doc.is(node, W, "commentRangeStart") {
        if !comments.iter().any(|open| open == id) {
            comments.push(id.to_owned());
        }
    } else {
        comments.retain(|open| open != id);
    }
}

/// The number of open fields after the field character `node`, with `fields` open before it.
fn field_mark(doc: &Document, node: NodeId, fields: usize) -> usize {
    match doc.attribute(node, Some(W), "fldCharType") {
        Some("begin") => fields + 1,
        Some("end") => fields.saturating_sub(1),
        _ => fields,
    }
}

/// The keys of the VML shape types (`v:shapetype`) of `doc` below `root`, in document order.
fn shape_types(doc: &Document, root: NodeId) -> Vec<NodeKey> {
    let mut found = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if doc.is(node, V, "shapetype") {
            found.extend(doc.key(node));
        }
        let children: Vec<NodeId> = doc.child_elements(node).collect();
        stack.extend(children.into_iter().rev());
    }
    found
}
