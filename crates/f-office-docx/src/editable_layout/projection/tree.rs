//! The windows of a body that the reader reads as a tree: the children that a change names,
//! read alone from the reading state before them, and kept when they end in the reading state
//! of the child after them and change nothing that the reading of other children looks up.

use std::ops::Range;

use f_office_xml::{Document, NodeId, NodeKey, XmlPart};

use super::states::{self, RawChildren, ReadingState, ReadingStates, ScannedChildren};
use super::{Children, Projection, Window, WindowBlocks, WindowRead, takes_marks};
use crate::Error;
use crate::body::{Block, Content};
use crate::editable_layout::{EditableLayoutEngine, blocks_any_content};
use crate::ns::{W, XML};
use crate::read_again::WindowAgain;
use crate::reader::settings::ReaderSettings;
use crate::revisions::WaitingDeletion;

/// The reading states of the body `body` of `part`, a version of the main part whose root
/// element is `root`, as the reader whose settings are `settings` reads it; `None` when the
/// reader cannot read a window of its children alone.
pub(super) fn first_states(
    part: &XmlPart,
    (root, body): (NodeKey, NodeKey),
    settings: ReaderSettings,
) -> Option<ReadingStates> {
    if !reads_windows(part, (root, body)) {
        return None;
    }
    let raw = part.document_of(root).ok()?;
    let found = raw_of(&raw, settings)?;
    let mut shown = raw;
    settings.accept_revisions(&mut shown);
    states_of(part, body, &shown, &found)
}

/// Whether the reader can read a window of the children of the body `body` of `part` alone:
/// neither the body nor the root element `root` says how the reader keeps white space, which
/// the reader of a window does not see.
pub(super) fn reads_windows(part: &XmlPart, (root, body): (NodeKey, NodeKey)) -> bool {
    [root, body]
        .iter()
        .all(|node| part.attribute(*node, Some(XML), "space").is_none())
}

/// What the scan of `doc`, a version of the main part with its tracked changes, finds in the
/// children of its body, as the reader whose settings are `settings` reads them.
pub(super) fn raw_of(doc: &Document, settings: ReaderSettings) -> Option<RawChildren> {
    let body = doc.child(doc.root().ok()?, W, "body")?;
    let nodes: Vec<NodeId> = doc.child_elements(body).collect();
    let (found, _) = states::raw_children(doc, &nodes, settings, WaitingDeletion::default());
    Some(found)
}

/// The reading states of the body `body` of `part`, from `shown`, the version as the reader's
/// markup mode shows it, and `raw`, what the scan of it with its tracked changes found.
pub(super) fn states_of(
    part: &XmlPart,
    body: NodeKey,
    shown: &Document,
    raw: &RawChildren,
) -> Option<ReadingStates> {
    let shown_body = shown.child(shown.root().ok()?, W, "body")?;
    let children = Children::of(part, body).keys;
    ReadingStates::of(shown, shown_body, &children, (raw, &marks_taken(part)))
}

/// Whether each block of `part` surely takes the marks that wait before it for a block, as
/// [`takes_marks`] says.
fn marks_taken(part: &XmlPart) -> impl Fn(NodeKey) -> bool + '_ {
    move |key| takes_marks(part, key)
}

/// A window made ready to read: its children as a document of their own with their tracked
/// changes, what the scan of them found, the reading state before them, and the places among
/// the children of the states of the children that they replace.
struct Prepared {
    doc: Document,
    raw: RawChildren,
    entry: ReadingState,
    places: Range<usize>,
}

impl EditableLayoutEngine {
    /// Reads the children of `window` of a body that the reader reads as a tree again, from the
    /// reading state before them, with their reading states; `None` when the window needs a
    /// reading of the whole body: a child that it replaces or reads holds a tracked change, a
    /// mark of a comment or a VML shape type, the state after it is not that before the child
    /// after it, or it changes a section, a table of contents or the names of the bookmarks, or
    /// holds a field that asks for them.
    pub(super) fn read_tree_window(&self, window: &Window) -> Result<Option<WindowRead>, Error> {
        let Some(prepared) = prepare(&self.projection, window, self.parsed.reader) else {
            return Ok(None);
        };
        let Prepared {
            doc,
            raw,
            entry,
            places,
        } = prepared;
        let comments = entry.comments.clone();
        let read = (doc, window.children.as_slice());
        let again =
            self.parsed
                .read_window_again(&self.package, read, (&comments, entry.deleted))?;
        let checked = again.and_then(|again| self.checked(window, (entry, &raw), again));
        Ok(checked.map(|(scanned, blocks)| WindowRead {
            blocks,
            states: Some((places, scanned)),
        }))
    }

    /// The blocks of `again`, the window `window` read again from the reading state `entry` with
    /// what the scan of it with its tracked changes found `raw`, with the states of its
    /// children; `None` when the window needs a reading of the whole body.
    fn checked(
        &self,
        window: &Window,
        (entry, raw): (ReadingState, &RawChildren),
        again: WindowAgain,
    ) -> Option<(ScannedChildren, WindowBlocks)> {
        let states = self.projection.states.as_ref()?;
        let part = self.projection.source.main();
        let takes = marks_taken(part);
        let scanning = (entry, (raw, &takes as states::TakesMarks<'_>));
        let (scanned, exit) = scan_window(&again.doc, window.children.len(), scanning)?;
        let joins = window.after.map_or(Some(true), |after| {
            states.get(after).map(|state| state.entry == exit)
        });
        let old = self
            .parsed
            .body
            .blocks
            .get(window.blocks.clone())
            .unwrap_or_default();
        let quiet = !again.asked
            && (again.settled || window.at_end)
            && joins == Some(true)
            && keeps_lookups(old, &again.blocks);
        if !quiet {
            return None;
        }
        let ends = self.window_ends(&window.blocks, again.ended)?;
        let blocks = WindowBlocks {
            blocks: again.blocks,
            children: again.children,
            ends,
        };
        Some((scanned, blocks))
    }
}

/// The window `window` of the body of `projection`'s source made ready to read, as the reader
/// whose settings are `settings` reads it; `None` when it needs a reading of the whole body.
fn prepare(projection: &Projection, window: &Window, settings: ReaderSettings) -> Option<Prepared> {
    let states = projection.states.as_ref()?;
    let part = projection.source.main();
    let places = states
        .between(window.before, window.after)
        .filter(|places| !states.marked(places))?;
    let joined = settings.accepts_revisions()
        && window
            .before
            .is_some_and(|before| states::joins_next(part, before));
    let entry = entry_of(states, window.before).filter(|_| !joined)?;
    let doc = window_document(part, projection.body, states, &window.children)?;
    let nodes: Vec<NodeId> = doc
        .child_elements(doc.root().ok()?)
        .take(window.children.len())
        .collect();
    let (raw, _) = states::raw_children(&doc, &nodes, settings, entry.deleted);
    if raw.values().any(|child| child.marked) {
        return None;
    }
    Some(Prepared {
        doc,
        raw,
        entry,
        places,
    })
}

/// The reading state after the child `before`, or at the body's start when there is none.
fn entry_of(states: &ReadingStates, before: Option<NodeKey>) -> Option<ReadingState> {
    before.map_or(Some(ReadingState::default()), |key| {
        states.get(key).map(|state| state.exit.clone())
    })
}

/// The children `children` of the body `body` of `part` as a document of their own, with the
/// VML shape types of the part after them for the reader to look up; `None` when a shape type
/// left the part.
fn window_document(
    part: &XmlPart,
    body: NodeKey,
    states: &ReadingStates,
    children: &[NodeKey],
) -> Option<Document> {
    let keys: Vec<NodeKey> = children
        .iter()
        .chain(states.shape_types())
        .copied()
        .collect();
    part.document_of_children(body, &keys).ok()
}

/// The states of the first `count` children of the window `doc`, scanned from the state
/// `entry` as [`states::scan`] scans, and the state after them.
fn scan_window(
    doc: &Document,
    count: usize,
    (entry, found): (ReadingState, (&RawChildren, states::TakesMarks<'_>)),
) -> Option<(ScannedChildren, ReadingState)> {
    let root = doc.root().ok()?;
    let nodes: Vec<NodeId> = doc.child_elements(root).take(count).collect();
    states::scan(doc, (root, &nodes), entry, found)
}

/// Whether the blocks `new` that take the place of `old` change nothing that the reading of
/// the other blocks looks up: a table of contents, or the names of the bookmarks.
fn keeps_lookups(old: &[Block], new: &[Block]) -> bool {
    crate::body::toc::read(old).is_none()
        && crate::body::toc::read(new).is_none()
        && bookmark_names(old) == bookmark_names(new)
}

/// The names of the bookmarks of `blocks`, sorted.
fn bookmark_names(blocks: &[Block]) -> Vec<String> {
    let names = std::cell::RefCell::new(Vec::new());
    blocks_any_content(blocks, &|content| {
        if let Content::Bookmark(name) = content {
            names.borrow_mut().push(name.clone());
        }
        false
    });
    let mut names = names.into_inner();
    names.sort_unstable();
    names
}
