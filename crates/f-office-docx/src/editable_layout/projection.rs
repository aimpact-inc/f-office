//! The step of the layout engine after each commit of its document's source (**Change
//! projection**): the engine reads again, through the body reader, the children of the body
//! that the commit's change set names, in their places of the body, puts their blocks in place of
//! the blocks that those children gave before, and lays out the pages again from the first page
//! that holds one of them. In a body that the reader reads as a tree, the children are read
//! from the reading state before them and checked against the state after them. A change of a
//! section, or a child that only a reading of the whole body reads, makes the engine read the
//! body again whole, and only its blocks that differ take the place of the old ones. A change of
//! the content of a table's cells lays out the table again from the rows that it changed.

mod body_index;
mod parts;
mod states;
mod tree;

use body_index::BodyIndex;
pub(crate) use parts::PartsChange;
use states::{ReadingStates, ScannedChildren};

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::ops::Range;
use std::rc::Rc;

use f_office_fonts::FontDb;
use f_office_opc::Package;
use f_office_xml::{CROSS_BLOCK_ELEMENTS, ChildList, NodeKey, XmlPart};

use super::{BlockSplice, DocFeatureFlags, EditableLayoutEngine, IncrementalEditUpdate, tail};
use crate::body::{Block, ParagraphId, SectionPart, Sections, all_paragraphs, paragraphs_mut};
use crate::comments::Comments;
use crate::layout::SectionLayout;
use crate::ns::W;
use crate::read_again::BodyAgain;
use crate::transaction::{
    BlockChange, ChangeSet, Commit, Edit, EditRange, HistoryMode, Refusal, SourceDocument,
    SourceStep,
};
use crate::{ArtPictures, Error, ParsedDocx};

/// Why an edit of an [`EditableLayoutEngine`] gave no new layout.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EditFailure {
    /// The transaction refused an edit and changed nothing.
    Refused(Refusal),
    /// The engine could not read the version that a transaction, an undo or a redo made: the
    /// source took the step back, and the engine and its source are as they were before it.
    Unread(Error),
    /// The engine's blocks left its document's source through an edit that did not go through
    /// the source ([`EditableLayoutEngine::update_paragraph`] or
    /// [`EditableLayoutEngine::splice_body_paragraphs`]), so the engine takes no edit of its
    /// source until the document is opened again.
    SourceLeft,
}

impl fmt::Display for EditFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(refusal) => write!(f, "the edit was refused: {refusal}"),
            Self::Unread(_) => f.write_str("the document's source could not be read"),
            Self::SourceLeft => {
                f.write_str("the layout left the document's source through another edit")
            }
        }
    }
}

impl std::error::Error for EditFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Refused(refusal) => Some(refusal),
            Self::Unread(error) => Some(error),
            Self::SourceLeft => None,
        }
    }
}

/// The source of an engine's document, with where its blocks come from in it.
#[derive(Debug)]
pub(super) struct Projection {
    source: SourceDocument,
    /// The `w:body` element of the main part.
    body: NodeKey,
    /// Where the blocks of the body come from among its children, while the engine can read a
    /// window of the children alone.
    windows: Option<Windows>,
}

/// Where the blocks of a body come from among its children, which the engine keeps while it
/// can read a window of the children alone: each block has a child that gave it, and the
/// children that gave the blocks follow the blocks' order.
#[derive(Debug)]
struct Windows {
    /// For each block of the body, the child of the body whose reading gave it.
    owners: Vec<NodeKey>,
    /// The element children of the body, of the version that the blocks show.
    children: BodyIndex,
    /// All the children of the body, of the same version.
    list: ChildList,
    /// The reading state at each child of a body that the reader reads as a tree.
    states: Option<ReadingStates>,
}

impl Windows {
    /// Where the blocks `blocks` of the body `body` of `part` come from, with the reading states
    /// that `states` gives for the element children in order, in a body that the reader reads
    /// as a tree (`streams` false); `None` when a block has no child that gave it, the children
    /// that gave the blocks do not follow their order, or a body that the reader reads as a
    /// tree has no reading states.
    fn of(
        part: &XmlPart,
        (body, blocks): (NodeKey, &[Block]),
        (streams, states): (bool, impl FnOnce(&[NodeKey]) -> Option<ReadingStates>),
    ) -> Option<Self> {
        let list = part.child_list(body)?;
        let keys: Vec<NodeKey> = part
            .children(body)
            .filter(|child| part.name(*child).is_some())
            .collect();
        let states = if streams { None } else { Some(states(&keys)?) };
        let children = BodyIndex::new(keys);
        let owners = owners_of(part, body, blocks)?;
        let numbers: Option<Vec<u64>> =
            owners.iter().map(|owner| children.number(*owner)).collect();
        numbers.filter(|numbers| numbers.is_sorted())?;
        Some(Self {
            owners,
            children,
            list,
            states,
        })
    }

    /// The first block that the child `key` gave, or where its blocks would stand among the
    /// blocks when it gave none; `None` when `key` is no child.
    fn first_block_of(&self, key: NodeKey) -> Option<usize> {
        let number = self.children.number(key)?;
        let below = |owner: &NodeKey| self.children.number(*owner) < Some(number);
        Some(self.owners.partition_point(below))
    }

    /// Whether the child `key` gave a block.
    fn gave_block(&self, key: NodeKey) -> bool {
        let first = self.first_block_of(key);
        first.and_then(|block| self.owners.get(block)) == Some(&key)
    }

    /// The last block that the child `key` gave; `None` when it gave none.
    fn last_block_of(&self, key: NodeKey) -> Option<usize> {
        let number = self.children.number(key)?;
        let up_to = |owner: &NodeKey| self.children.number(*owner) <= Some(number);
        let block = self.owners.partition_point(up_to).checked_sub(1)?;
        (self.owners.get(block) == Some(&key)).then_some(block)
    }
}

impl Projection {
    /// The source of the document `parsed`, read from its package `package`.
    pub(super) fn read(package: &Package, parsed: &ParsedDocx) -> Result<Self, Error> {
        let source = parsed.source_document(package)?;
        let part = source.main();
        let root = part.root_element().map_err(Error::Xml)?;
        let body = part
            .children(root)
            .find(|child| part.is(*child, W, "body"))
            .ok_or(Error::NoBody)?;
        let mut projection = Self {
            source,
            body,
            windows: None,
        };
        projection.windows = projection.windows_of(parsed);
        Ok(projection)
    }

    /// Where the blocks of `parsed`, a reading of the source's current version, come from among
    /// the children of the body, while the engine can read a window of the children alone.
    fn windows_of(&self, parsed: &ParsedDocx) -> Option<Windows> {
        let part = self.source.main();
        let root = part.root_element().ok()?;
        let states =
            |keys: &[NodeKey]| tree::first_states(part, (root, self.body), keys, parsed.reader);
        let blocks = (self.body, parsed.body.blocks.as_slice());
        Windows::of(part, blocks, (parsed.body_streams, states))
    }
}

#[cfg(test)]
thread_local! {
    /// Whether the readings of a version on this thread fail, as the tests ask.
    static FAIL_READS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Makes the readings of a version on this thread fail, or read again.
#[cfg(test)]
pub(super) fn fail_reads(fail: bool) {
    FAIL_READS.with(|reads| reads.set(fail));
}

#[cfg(test)]
impl EditableLayoutEngine {
    /// The document's source, for the tests to change its settings.
    pub(super) fn source_mut(&mut self) -> &mut SourceDocument {
        &mut self.projection.source
    }

    /// Checks that what the engine keeps of where the blocks come from among the body's
    /// children is what a walk of the current version's body finds: its element children in
    /// order with growing numbers, its child list, and the child that gave each block.
    pub(super) fn assert_windows_fresh(&self) {
        let projection = &self.projection;
        let Some(windows) = &projection.windows else {
            return;
        };
        let (part, body) = (projection.source.main(), projection.body);
        let fresh: Vec<NodeKey> = part
            .children(body)
            .filter(|child| part.name(*child).is_some())
            .collect();
        let index = &windows.children;
        assert_eq!(
            index.keys(0..index.len()),
            fresh.as_slice(),
            "the body index"
        );
        let numbers: Vec<Option<u64>> = fresh.iter().map(|key| index.number(*key)).collect();
        assert!(
            numbers.is_sorted_by(|a, b| a < b),
            "the numbers of the body index"
        );
        let list = part.child_list(body).unwrap_or_else(|| unreachable!());
        let changes = list.changes_since(&windows.list);
        let changes = (changes.start, changes.removed, changes.inserted);
        assert_eq!(changes, (list.len(), 0, 0), "the kept child list");
        let owners = owners_of(part, body, &self.parsed.body.blocks);
        assert_eq!(
            owners.as_ref(),
            Some(&windows.owners),
            "the children that gave the blocks"
        );
    }
}

/// What a change set asks the engine to read again.
enum Reach {
    /// Nothing of the body changed.
    Nothing,
    /// The children of the body of a window.
    Window(Window),
    /// The whole body.
    Whole,
}

/// What the engine read again of the current version of its source, before it changes
/// anything.
enum Read {
    /// Nothing that the layout shows changed.
    Nothing,
    /// The children of a window, read alone.
    Window(Window, WindowRead),
    /// The whole body.
    Whole(Box<WholeRead>),
}

/// What a reading of the children of a window alone gave: their blocks and, in a body that the
/// reader reads as a tree, the places among the children of the reading states of the children
/// that they replace, with their own states.
struct WindowRead {
    blocks: WindowBlocks,
    states: Option<ScannedChildren>,
}

/// What a reading of the whole body gave, with what the engine takes from it.
struct WholeRead {
    again: BodyAgain,
    /// Where the blocks come from among the children, while a window of them can be read alone.
    windows: Option<Windows>,
    /// The comments read again, with the identities of the engine's paragraphs; `None` when
    /// they are the engine's.
    comments: Option<Comments>,
    /// The sections read again, when a section or a comment changed, so that the whole
    /// document is laid out again.
    sections: Option<Sections<SectionLayout>>,
}

/// Children of the body that the engine reads again together, and the blocks that they gave
/// before.
struct Window {
    /// The children, in order, in the current version.
    children: Vec<NodeKey>,
    /// The places among the element children before the change of the children that they
    /// replace.
    places: Range<usize>,
    /// All the children of the body in the current version.
    list: ChildList,
    /// The blocks that they gave before the change.
    blocks: Range<usize>,
    /// Whether they run to the body's last child before its own `w:sectPr`.
    at_end: bool,
    /// The child before them, if any.
    before: Option<NodeKey>,
    /// The child after them, if any.
    after: Option<NodeKey>,
}

/// Blocks that the children of a window gave when they were read again.
struct WindowBlocks {
    blocks: Vec<Block>,
    /// For each block, the index among the window's children of the child that gave it.
    children: Vec<usize>,
    /// The new ends of the sections that paragraphs among the window's old blocks end, each by
    /// the index of its section.
    ends: Vec<(usize, usize)>,
}

impl EditableLayoutEngine {
    /// The editable source of the engine's document. The layout shows its current version,
    /// unless an edit outside it ([`EditableLayoutEngine::update_paragraph`] or
    /// [`EditableLayoutEngine::splice_body_paragraphs`]) changed the blocks: the engine then
    /// takes no edit of its source until the document is opened again.
    #[must_use]
    pub fn source(&self) -> &SourceDocument {
        &self.projection.source
    }

    /// Sets the revision author of the engine's source, whose name the tracked changes of its
    /// edits record while the document tracks its changes
    /// ([`SourceDocument::set_revision_author`]). It changes no page.
    pub fn set_revision_author(&mut self, author: Option<String>) {
        self.projection.source.set_revision_author(author);
    }

    /// Runs `edits` as one transaction on the document's source, with `selection` the selection
    /// before it, and lays out again what the transaction changed: the blocks that its change set
    /// names are read again in their places, and the pages from the first that holds one of
    /// them are laid out again until they converge with the pages before.
    ///
    /// # Errors
    ///
    /// Returns [`EditFailure::Refused`] when the transaction refuses an edit,
    /// [`EditFailure::Unread`] when the engine cannot read the version that it made, which the
    /// source then takes back, so that the engine and its source are as they were, and
    /// [`EditFailure::SourceLeft`] once the blocks left the source.
    pub fn edit(
        &mut self,
        edits: &[Edit],
        (selection, mode): (Option<EditRange>, HistoryMode),
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<(Commit, IncrementalEditUpdate), EditFailure> {
        self.in_source()?;
        let (commit, step) = self
            .projection
            .source
            .apply_step(edits, selection, mode)
            .map_err(EditFailure::Refused)?;
        let update = self.project_commit(&commit.changes, step, (fonts, art))?;
        Ok((commit, update))
    }

    /// Makes the version before the last transaction current again and lays out what the undo
    /// changed; `None` when no transaction is left to undo.
    ///
    /// # Errors
    ///
    /// Returns [`EditFailure::Unread`] when the engine cannot read the version that it made
    /// current, which the source then takes back, so that the engine and its source are as they
    /// were, and [`EditFailure::SourceLeft`] once the blocks left the source.
    pub fn undo(
        &mut self,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<Option<(Commit, IncrementalEditUpdate)>, EditFailure> {
        self.in_source()?;
        let Some((commit, step)) = self.projection.source.undo_step() else {
            return Ok(None);
        };
        let update = self.project_commit(&commit.changes, step, (fonts, art))?;
        Ok(Some((commit, update)))
    }

    /// Makes the version after the last undone transaction current again and lays out what the
    /// redo changed; `None` when no undone transaction is left.
    ///
    /// # Errors
    ///
    /// Returns [`EditFailure::Unread`] when the engine cannot read the version that it made
    /// current, which the source then takes back, so that the engine and its source are as they
    /// were, and [`EditFailure::SourceLeft`] once the blocks left the source.
    pub fn redo(
        &mut self,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<Option<(Commit, IncrementalEditUpdate)>, EditFailure> {
        self.in_source()?;
        let Some((commit, step)) = self.projection.source.redo_step() else {
            return Ok(None);
        };
        let update = self.project_commit(&commit.changes, step, (fonts, art))?;
        Ok(Some((commit, update)))
    }

    /// Shows `edits` on the source's committed version as the composition of an input method,
    /// in place of the composition that it showed before ([`SourceDocument::compose`]), and
    /// lays out again what the composition changed, as [`EditableLayoutEngine::edit`] does,
    /// with no new version and no step of the history.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`EditableLayoutEngine::edit`].
    pub fn compose(
        &mut self,
        edits: &[Edit],
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<(Commit, IncrementalEditUpdate), EditFailure> {
        self.in_source()?;
        let (commit, step) = self
            .projection
            .source
            .compose_step(edits)
            .map_err(EditFailure::Refused)?;
        let update = self.project_commit(&commit.changes, step, (fonts, art))?;
        Ok((commit, update))
    }

    /// Takes back the composition that the source shows ([`SourceDocument::end_composition`])
    /// and lays out again what it changed; `None` when the source shows none.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`EditableLayoutEngine::undo`].
    pub fn end_composition(
        &mut self,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<Option<(Commit, IncrementalEditUpdate)>, EditFailure> {
        self.in_source()?;
        let Some((commit, step)) = self.projection.source.end_composition_step() else {
            return Ok(None);
        };
        let update = self.project_commit(&commit.changes, step, (fonts, art))?;
        Ok(Some((commit, update)))
    }

    /// Whether the engine takes edits of its source: [`EditFailure::SourceLeft`] once its blocks
    /// left it.
    const fn in_source(&self) -> Result<(), EditFailure> {
        if self.source_left {
            Err(EditFailure::SourceLeft)
        } else {
            Ok(())
        }
    }

    /// The last body block that the child of the body that holds the source's node `key` gave,
    /// such as the block of a paragraph or of the table whose cell holds it; `None` when the
    /// node lies outside the body or the engine knows no owners of its blocks.
    #[must_use]
    pub fn body_block_of(&self, key: NodeKey) -> Option<usize> {
        let projection = &self.projection;
        let child = child_of(projection.source.main(), projection.body, key)?;
        projection.windows.as_ref()?.last_block_of(child)
    }

    /// Lays out again what a commit of the source changed: the change set `changes`, with the
    /// parts beside the main part that the source's current version changed or added when the
    /// commit changed any of them.
    fn project_commit(
        &mut self,
        changes: &ChangeSet,
        step: SourceStep,
        fonts: (&FontDb, &ArtPictures),
    ) -> Result<IncrementalEditUpdate, EditFailure> {
        let changed_parts = if changes.parts.is_empty() {
            Vec::new()
        } else {
            self.projection.source.changed_parts()
        };
        let parts: Vec<(&str, &[u8])> = changed_parts
            .iter()
            .map(|part| (part.name.as_str(), &*part.bytes))
            .collect();
        let names: Vec<&str> = changes.parts.iter().map(String::as_str).collect();
        let change = PartsChange {
            parts: &parts,
            changed: &names,
        };
        self.project((changes, &change), step, fonts)
    }

    /// Lays out again what `changes` changed in the current version of the source, which the
    /// source's step `step` made, with the parts beside the main part that `parts` says the
    /// step changed. The engine reads everything that it needs before it changes anything.
    ///
    /// # Errors
    ///
    /// Returns [`EditFailure::Unread`] when the engine cannot read the version: the source then
    /// takes the step back, and the engine and its source are as they were before it.
    pub(crate) fn project(
        &mut self,
        (changes, parts): (&ChangeSet, &PartsChange<'_>),
        step: SourceStep,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<IncrementalEditUpdate, EditFailure> {
        let replaced = match self.read_parts(parts) {
            Ok(parts::PartsRead::Same) => None,
            Ok(parts::PartsRead::Alone(again)) => Some(self.swap_parts(*again)),
            Ok(parts::PartsRead::Whole(whole)) => {
                return Ok(self.put_reparsed(*whole, (fonts, art)));
            }
            Err(error) => return Err(self.refuse(step, error)),
        };
        match self.read_changes(changes) {
            Ok(read) => Ok(self.put(read, (fonts, art))),
            Err(error) => {
                if let Some(kept) = replaced {
                    self.swap_parts(kept);
                }
                Err(self.refuse(step, error))
            }
        }
    }

    /// Takes back the source's step `step`, whose version the engine could not read for
    /// `error`.
    fn refuse(&mut self, step: SourceStep, error: Error) -> EditFailure {
        self.projection.source.take_back(step);
        EditFailure::Unread(error)
    }

    /// Reads again what `changes` changed in the current version of the source, and changes
    /// nothing.
    fn read_changes(&self, changes: &ChangeSet) -> Result<Read, Error> {
        #[cfg(test)]
        if FAIL_READS.with(std::cell::Cell::get) {
            return Err(Error::NoBody);
        }
        let window = match self.reach(changes) {
            Reach::Nothing => return Ok(Read::Nothing),
            Reach::Window(window) => window,
            Reach::Whole => return Ok(Read::Whole(Box::new(self.read_whole()?))),
        };
        let windows = self.projection.windows.as_ref();
        let tree = windows.is_some_and(|windows| windows.states.is_some());
        let read = if tree {
            self.read_tree_window(&window)?
        } else {
            self.read_window(&window)?
        };
        match read {
            Some(read) => Ok(Read::Window(window, read)),
            None => Ok(Read::Whole(Box::new(self.read_whole()?))),
        }
    }

    /// Puts what the engine read again, `read`, in place, and lays out the pages again from
    /// the first that it changed.
    fn put(&mut self, read: Read, (fonts, art): (&FontDb, &ArtPictures)) -> IncrementalEditUpdate {
        match read {
            Read::Nothing => self.unchanged_update(),
            Read::Window(window, read) => self.put_window(&window, read, (fonts, art)),
            Read::Whole(whole) => self.put_whole(*whole, (fonts, art)),
        }
    }

    /// What `changes` asks the engine to read again.
    fn reach(&self, changes: &ChangeSet) -> Reach {
        let projection = &self.projection;
        if changes.blocks.is_empty() {
            return Reach::Nothing;
        }
        let Some(windows) = &projection.windows else {
            return Reach::Whole;
        };
        let part = projection.source.main();
        if removes_child(windows, changes) {
            return Reach::Whole;
        }
        let Some(children) = Children::since(part, projection.body, windows) else {
            return Reach::Whole;
        };
        let Some(span) = children.changed(part, (windows, projection.body), changes) else {
            return Reach::Nothing;
        };
        match children.window(part, windows, (span, &self.section_ends())) {
            Some(window) => Reach::Window(window),
            None => Reach::Whole,
        }
    }

    /// The ends of the sections before the last, each the index after its last block.
    fn section_ends(&self) -> HashSet<usize> {
        let count = self.parsed.sections.count();
        self.parsed
            .sections
            .iter()
            .take(count - 1)
            .map(|section| section.end)
            .collect()
    }

    /// Reads the children of `window` again one at a time, as the reader reads a body that
    /// reads one child at a time; `None` when they do not read alone or change a section.
    fn read_window(&self, window: &Window) -> Result<Option<WindowRead>, Error> {
        let part = self.projection.source.main();
        if !window
            .children
            .iter()
            .all(|child| !holds_context(part, *child))
        {
            return Ok(None);
        }
        let documents = window
            .children
            .iter()
            .map(|child| part.document_of(*child))
            .collect::<Result<Vec<_>, _>>()
            .map_err(Error::Xml)?;
        let Some(again) = self.parsed.read_children_again(&self.package, documents)? else {
            return Ok(None);
        };
        if !again.settled && !window.at_end {
            return Ok(None);
        }
        let Some(ends) = self.window_ends(&window.blocks, again.ended) else {
            return Ok(None);
        };
        let blocks = WindowBlocks {
            blocks: again.blocks,
            children: again.children,
            ends,
        };
        Ok(Some(WindowRead {
            blocks,
            states: None,
        }))
    }

    /// Puts the blocks `read` that the children of `window` gave when they were read again in
    /// place of those that they gave before, with their reading states, and lays out the pages
    /// again from the first that holds one of them: a table that takes the place of a table lays
    /// out the rows that changed.
    fn put_window(
        &mut self,
        window: &Window,
        read: WindowRead,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        let WindowRead {
            blocks: mut read,
            states: scanned,
        } = read;
        let projection = &mut *self.projection;
        let blocks = &self.parsed.body.blocks;
        let old = blocks.get(window.blocks.clone()).unwrap_or_default();
        keep_identities(projection.source.main(), old, &mut read.blocks);
        if let Some(windows) = &mut projection.windows {
            if let (Some(states), Some(scanned)) = (&mut windows.states, scanned) {
                states.splice(windows.children.keys(window.places.clone()), scanned);
            }
            windows
                .children
                .splice(window.places.clone(), &window.children);
            windows.list = window.list.clone();
            let given = read
                .children
                .iter()
                .filter_map(|index| window.children.get(*index).copied());
            windows.owners.splice(window.blocks.clone(), given);
        }
        if DocFeatureFlags::read_in(old) || DocFeatureFlags::read_in(&read.blocks) {
            let before = blocks.get(..window.blocks.start).unwrap_or_default();
            let after = blocks.get(window.blocks.end..).unwrap_or_default();
            self.doc_flags = DocFeatureFlags::of(&self.parsed, &[before, &read.blocks, after]);
        }
        let one_table = matches!(old, [Block::Table(_)]) && read.ends.is_empty();
        if let (true, [Block::Table(table)]) = (one_table, read.blocks.as_mut_slice()) {
            let table = std::mem::take(table.as_mut());
            return self.replace_table(window.blocks.start, table, (fonts, art));
        }
        let splice = BlockSplice {
            start: window.blocks.start,
            removed: window.blocks.len(),
            blocks: read.blocks,
            ends: read.ends,
        };
        self.splice_settled(splice, (fonts, art))
    }

    /// The new ends of the sections that paragraphs among the blocks `blocks` end, each by the
    /// index of its section, from the parts `ended` that the blocks that take their place end;
    /// `None` when those parts change a section.
    fn window_ends(
        &self,
        blocks: &Range<usize>,
        ended: Vec<SectionPart>,
    ) -> Option<Vec<(usize, usize)>> {
        let count = self.parsed.sections.count();
        let indices: Vec<usize> = (0..count - 1)
            .filter(|index| {
                self.parsed
                    .sections
                    .get(*index)
                    .is_some_and(|section| blocks.start < section.end && section.end <= blocks.end)
            })
            .collect();
        if indices.len() != ended.len() {
            return None;
        }
        let ends = indices
            .iter()
            .zip(&ended)
            .map(|(index, part)| (*index, blocks.start + part.end))
            .collect();
        let read = indices.into_iter().zip(ended).collect();
        let placing = (self.parsed.reader, self.parsed.settings.gutter_at_top);
        self.parsed
            .body
            .keeps_sections(read, placing)
            .then_some(ends)
    }

    /// Reads the whole body of the current version again, with what the engine takes from it:
    /// the reading states and the owners of the blocks, the comments when they changed, and
    /// the sections when a section or a comment changed.
    fn read_whole(&self) -> Result<WholeRead, Error> {
        crate::work::count(crate::work::Counter::WholeReads, 1);
        let projection = &self.projection;
        let part = projection.source.main();
        let root = part.root_element().map_err(Error::Xml)?;
        let document = part.document_of(root).map_err(Error::Xml)?;
        let tree = !self.parsed.body_streams && tree::reads_windows(part, (root, projection.body));
        let raw = tree
            .then(|| tree::raw_of(&document, self.parsed.reader))
            .flatten();
        let mut again = self.parsed.read_body_again(&self.package, document)?;
        keep_identities(part, &self.parsed.body.blocks, &mut again.body.blocks);
        let _ = super::compute_buffer_fills(
            &mut again.body.blocks,
            self.parsed.reader,
            &self.rel_target_lens,
        );
        let states =
            |keys: &[NodeKey]| raw.and_then(|raw| tree::states_of(part, &again.doc, keys, &raw));
        let blocks = (projection.body, again.body.blocks.as_slice());
        let windows = Windows::of(part, blocks, (self.parsed.body_streams, states));
        let comments = self.comments_again(std::mem::take(&mut again.comments));
        let sections = if comments.is_none() && self.same_sections(&again) {
            None
        } else {
            let parts = &again.body.sections;
            Some(self.parsed.sections_again(&self.package, parts)?)
        };
        Ok(WholeRead {
            again,
            windows,
            comments,
            sections,
        })
    }

    /// Puts the whole body read again, `whole`, in place, and lays out the pages again from the
    /// first block that differs, or the whole document when a section or a comment changed.
    fn put_whole(
        &mut self,
        mut whole: WholeRead,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        self.projection.windows = whole.windows;
        if let Some(comments) = whole.comments {
            self.parsed.comments = Rc::new(comments);
        }
        self.parsed.raw_comments = std::mem::take(&mut whole.again.raw_comments);
        self.parsed.revisions = std::mem::take(&mut whole.again.revisions);
        match whole.sections {
            Some(sections) => self.lay_out_again(whole.again, sections, (fonts, art)),
            None => self.splice_differing(whole.again, (fonts, art)),
        }
    }

    /// Takes the body `again` read again, with its sections `sections`, and lays out the pages
    /// again from the body's start, as far as the viewport needs them when it can.
    fn lay_out_again(
        &mut self,
        again: BodyAgain,
        sections: Sections<SectionLayout>,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        let old = &self.parsed.body.blocks;
        let new = &again.body.blocks;
        let same = super::same_paragraph_blocks(old, new);
        let block_delta =
            isize::try_from(new.len()).unwrap_or(0) - isize::try_from(old.len()).unwrap_or(0);
        self.parsed.sections = sections;
        self.parsed.body = again.body;
        self.doc_flags = DocFeatureFlags::of(&self.parsed, &[&self.parsed.body.blocks]);
        self.buffer_fills = super::compute_buffer_fills(
            &mut self.parsed.body.blocks,
            self.parsed.reader,
            &self.rel_target_lens,
        );
        self.reflow_from_body_start((same, block_delta), (fonts, art))
    }

    /// Whether the sections of `again`, the body read again, are the engine's, whatever their
    /// ends.
    fn same_sections(&self, again: &BodyAgain) -> bool {
        let old = &self.parsed.body.sections;
        again.body.sections.count() == old.count()
            && again.body.sections.iter().zip(old).all(|(new, old)| {
                let at_old_end = SectionPart {
                    end: old.end,
                    ..new.clone()
                };
                at_old_end == *old
            })
    }

    /// Puts the blocks of `again`, the body read again, that differ from the engine's in place
    /// of them, with the ends of its sections, and lays out the pages again from the first that
    /// holds one of them.
    fn splice_differing(
        &mut self,
        mut again: BodyAgain,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        let old = &self.parsed.body.blocks;
        let new = &again.body.blocks;
        let same_start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        let room = old.len().min(new.len()) - same_start;
        let same_end = old
            .iter()
            .rev()
            .zip(new.iter().rev())
            .take(room)
            .take_while(|(a, b)| a == b)
            .count();
        let removed = old.len() - same_start - same_end;
        let added = new.len() - same_start - same_end;
        let ends = again
            .body
            .sections
            .iter()
            .enumerate()
            .map(|(index, part)| (index, part.end))
            .collect();
        self.doc_flags = DocFeatureFlags::of(&self.parsed, &[&again.body.blocks]);
        let blocks = again
            .body
            .blocks
            .drain(same_start..same_start + added)
            .collect();
        self.parsed.body.table_of_contents = again.body.table_of_contents.take();
        self.parsed.body.sections = again.body.sections;
        if removed == 0 && added == 0 {
            return self.unchanged_update();
        }
        let splice = BlockSplice {
            start: same_start,
            removed,
            blocks,
            ends,
        };
        self.splice_settled(splice, (fonts, art))
    }

    /// Lays out the paragraphs that wait for their layout before the last block that `splice`
    /// replaces, then puts its blocks in place, without the unchanged blocks at its start.
    fn splice_settled(
        &mut self,
        splice: BlockSplice,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        if splice.removed == 0 && splice.blocks.is_empty() {
            return self.unchanged_update();
        }
        let splice = splice.without_unchanged_start(&self.parsed.body.blocks);
        let last_touched = splice.start + splice.removed.max(1) - 1;
        let settled = self.reflow_through_block(last_touched, (fonts, art));
        let update = self.splice_blocks_settled(splice, (fonts, art));
        tail::merge_updates(settled, update)
    }

    /// The comments `comments`, read again, with the identities of the paragraphs of the
    /// engine's comments of the same IDs; `None` when they are the engine's.
    fn comments_again(&self, mut comments: Comments) -> Option<Comments> {
        for (id, comment) in &mut comments.by_id {
            if let Some(old) = self.parsed.comments.by_id.get(id) {
                let old = all_paragraphs(&old.blocks);
                for (new, old) in paragraphs_mut(&mut comment.blocks).into_iter().zip(old) {
                    new.id = old.id;
                }
            }
        }
        (comments != *self.parsed.comments).then_some(comments)
    }

    /// The update of a commit that changed nothing that the layout shows.
    pub(super) fn unchanged_update(&self) -> IncrementalEditUpdate {
        IncrementalEditUpdate {
            dirty_pages: Vec::new(),
            fast_path: true,
            reflowed_pages: 0,
            converged_early: false,
            deferred_fields_dirty: self.deferred_fields_dirty,
            total_pages: self.pages.len(),
            laid_out_blocks: 0..0,
            fast_path_bailout: None,
            reflow_reason: None,
            converged_after_pages: Some(0),
        }
    }
}

/// The element children of the body of the current version, as the body index of the version
/// that the engine shows and the changes since it give them: the children at the places
/// `at..at + removed` of the index left, and `inserted` took their place.
struct Children<'a> {
    index: &'a BodyIndex,
    /// All the children of the body in the current version.
    list: ChildList,
    at: usize,
    removed: usize,
    inserted: Vec<NodeKey>,
    /// The place among `inserted` of each of them.
    inserted_at: HashMap<NodeKey, usize>,
    /// The number of children before the body's own `w:sectPr`, or of all children.
    last: usize,
}

impl<'a> Children<'a> {
    /// The element children of the body `body` of `part`, the current version, from the
    /// children of the version that `windows` shows and the child changes since it; `None`
    /// when the body has no child list.
    fn since(part: &XmlPart, body: NodeKey, windows: &'a Windows) -> Option<Self> {
        let list = part.child_list(body)?;
        let old = &windows.list;
        let index = &windows.children;
        let changes = list.changes_since(old);
        let old_place = |at: usize| old.get(at).and_then(|key| index.place(key));
        let gone = changes.start..changes.start + changes.removed;
        let removed = gone.clone().filter(|at| old_place(*at).is_some()).count();
        let at = gone.clone().find_map(old_place).unwrap_or_else(|| {
            let before = (0..changes.start).rev().find_map(old_place);
            before.map_or(0, |place| place + 1)
        });
        let inserted: Vec<NodeKey> = (changes.start..changes.start + changes.inserted)
            .filter_map(|at| list.get(at))
            .filter(|key| part.name(*key).is_some())
            .collect();
        let inserted_at = inserted
            .iter()
            .enumerate()
            .map(|(at, key)| (*key, at))
            .collect();
        let mut children = Self {
            index,
            list,
            at,
            removed,
            inserted,
            inserted_at,
            last: 0,
        };
        let count = children.len();
        let own_section = count
            .checked_sub(1)
            .and_then(|place| children.key(place))
            .is_some_and(|key| part.is(key, W, "sectPr"));
        children.last = count - usize::from(own_section);
        Some(children)
    }

    /// The number of children.
    fn len(&self) -> usize {
        self.index.len() - self.removed + self.inserted.len()
    }

    /// The child at the place `place`.
    fn key(&self, place: usize) -> Option<NodeKey> {
        let after = self.at + self.inserted.len();
        if place < self.at {
            self.index.key(place)
        } else if place < after {
            self.inserted.get(place - self.at).copied()
        } else {
            self.index.key(place - after + self.at + self.removed)
        }
    }

    /// The place of the child `key`; `None` when it is no child.
    fn place(&self, key: NodeKey) -> Option<usize> {
        if let Some(at) = self.inserted_at.get(&key) {
            return Some(self.at + at);
        }
        let old = self.index.place(key)?;
        if old < self.at {
            Some(old)
        } else if old < self.at + self.removed {
            None
        } else {
            Some(old - self.removed + self.inserted.len())
        }
    }

    /// The places among the children of the version that the engine shows of the children
    /// that the children at the places `span` replace, when `span` holds the places of the
    /// children that the change put in.
    fn old_places(&self, span: &Range<usize>) -> Range<usize> {
        span.start..span.end - self.inserted.len() + self.removed
    }

    /// The children that `changes` changed or added, with the places of the children that gave
    /// blocks of `windows` and that it removed, and the places of the children that the
    /// changes put in or took out: the first of them and the place after the last; `None`
    /// when it changed none of the body's children.
    fn changed(
        &self,
        part: &XmlPart,
        (windows, body): (&Windows, NodeKey),
        changes: &ChangeSet,
    ) -> Option<Range<usize>> {
        let mut span: Option<Range<usize>> = None;
        let mut widen = |place: Range<usize>| {
            span = Some(match span.take() {
                Some(known) => known.start.min(place.start)..known.end.max(place.end),
                None => place,
            });
        };
        if self.removed > 0 || !self.inserted.is_empty() {
            widen(self.at..self.at + self.inserted.len());
        }
        let owners = &windows.owners;
        for change in &changes.blocks {
            if let BlockChange::Removed { node } = change {
                let first = windows.first_block_of(*node);
                if let Some(block) = first.filter(|block| owners.get(*block) == Some(node)) {
                    let place = self.place_after(owners.get(..block).unwrap_or_default());
                    widen(place..place);
                }
                continue;
            }
            let index = child_of(part, body, change.node()).and_then(|child| self.place(child));
            if let Some(index) = index {
                widen(index..index + 1);
            }
        }
        span
    }

    /// The place after the last of `owners` that is still a child.
    fn place_after(&self, owners: &[NodeKey]) -> usize {
        owners
            .iter()
            .rev()
            .find_map(|owner| self.place(*owner))
            .map_or(0, |index| index + 1)
    }

    /// The window of the children `span` that the engine reads again together, widened until
    /// its reading starts and ends where nothing waits, from the blocks `owners` gave and, in a
    /// body that the reader reads as a tree, the reading states `states`, with `ends` the ends
    /// of the sections before the last; `None` when a child outside it gave a block among its
    /// blocks.
    fn window(
        &self,
        part: &XmlPart,
        windows: &Windows,
        (mut span, ends): (Range<usize>, &HashSet<usize>),
    ) -> Option<Window> {
        let (owners, states) = (windows.owners.as_slice(), windows.states.as_ref());
        loop {
            let mut wider = self.settled(part, span.clone(), states.is_some());
            if let Some(states) = states {
                wider = self.carried(states, wider);
            }
            let blocks = self.blocks(owners, &wider)?;
            let wider = self.through_section_end((owners, ends), &blocks, wider);
            if wider == span {
                return Some(Window {
                    children: span.clone().filter_map(|at| self.key(at)).collect(),
                    places: self.old_places(&span),
                    list: self.list.clone(),
                    at_end: span.end >= self.last,
                    before: span.start.checked_sub(1).and_then(|at| self.key(at)),
                    after: self.key(span.end),
                    blocks,
                });
            }
            span = wider;
        }
    }

    /// `span` widened to children whose reading starts and ends where no bookmark and no mark
    /// of a content control waits: after a block that takes them or at the body's start, and
    /// through such a block or to the body's last child before its own `w:sectPr`. In a body
    /// that the reader reads one child at a time (`tree` false), every paragraph and table
    /// takes them; in one that it reads as a tree, the marks of a content control at the
    /// body's level pass a block without a first run, so only [`takes_marks`] counts.
    fn settled(&self, part: &XmlPart, mut span: Range<usize>, tree: bool) -> Range<usize> {
        let quiet = |index: usize| {
            self.key(index).is_some_and(|key| {
                let block = part.is(key, W, "p") || part.is(key, W, "tbl");
                block && (!tree || takes_marks(part, key))
            })
        };
        while span.start > 0 && !quiet(span.start - 1) {
            span.start -= 1;
        }
        span.end = span.end.max(span.start);
        while span.end < self.last && (span.end == span.start || !quiet(span.end - 1)) {
            span.end += 1;
        }
        span
    }

    /// `span` widened to children before and after which no complex field is open, as the
    /// reading states `states` of the children outside it say.
    fn carried(&self, states: &ReadingStates, mut span: Range<usize>) -> Range<usize> {
        let state = |index: usize| self.key(index).and_then(|key| states.get(key));
        while span.start > 0 && state(span.start - 1).is_some_and(|state| state.exit.fields > 0) {
            span.start -= 1;
        }
        while span.end < self.last && state(span.end).is_some_and(|state| state.entry.fields > 0) {
            span.end += 1;
        }
        span
    }

    /// `span`, whose children gave the blocks `blocks` of the blocks `owners` gave, widened
    /// through the child that gave the paragraph that ends a section after them, when that
    /// section's end, one of `ends`, follows their last block: the flags of that paragraph
    /// follow the block before it.
    fn through_section_end(
        &self,
        (owners, ends): (&[NodeKey], &HashSet<usize>),
        blocks: &Range<usize>,
        span: Range<usize>,
    ) -> Range<usize> {
        let next = owners
            .get(blocks.end)
            .filter(|_| ends.contains(&(blocks.end + 1)))
            .and_then(|owner| self.place(*owner));
        match next {
            Some(next) if next >= span.end => span.start..next + 1,
            _ => span,
        }
    }

    /// The blocks that the children `span` gave, of the blocks `owners` gave before: those
    /// after the blocks of children before `span` and before the blocks of children after it;
    /// `None` when a child outside `span` gave a block among them. The children that gave the
    /// blocks follow the blocks' order, and `span` holds the places of the children that the
    /// change put in or took out, so the children before `span` gave the first blocks and
    /// those after it the last, and a halving finds where they end.
    fn blocks(&self, owners: &[NodeKey], span: &Range<usize>) -> Option<Range<usize>> {
        let before = |owner: &NodeKey| self.place(*owner).is_some_and(|at| at < span.start);
        let after = |owner: &NodeKey| self.place(*owner).is_some_and(|at| at >= span.end);
        let start = owners.partition_point(before);
        let end = owners.partition_point(|owner| !after(owner));
        let inside = owners.get(start..end)?;
        inside
            .iter()
            .all(|owner| !before(owner) && !after(owner))
            .then_some(start..end)
    }
}

/// The child of `body` that holds `node`, `node` itself among them.
fn child_of(part: &XmlPart, body: NodeKey, node: NodeKey) -> Option<NodeKey> {
    let mut at = node;
    loop {
        let parent = part.parent(at)?;
        if parent == body {
            return Some(at);
        }
        at = parent;
    }
}

/// For each of `blocks`, the child of `body` that the reader read it from: a block without a
/// source, such as the paragraph that a paragraph inside a run's text element ends, comes from
/// the child of the block after it. `None` when a block has none.
fn owners_of(part: &XmlPart, body: NodeKey, blocks: &[Block]) -> Option<Vec<NodeKey>> {
    let mut owners: Vec<Option<NodeKey>> = blocks
        .iter()
        .map(|block| {
            let source = match block {
                Block::Paragraph(paragraph) => &paragraph.source,
                Block::Table(table) => &table.source,
            };
            source.key(part).and_then(|key| child_of(part, body, key))
        })
        .collect();
    let mut next = None;
    for owner in owners.iter_mut().rev() {
        match owner {
            Some(key) => next = Some(*key),
            None => *owner = next,
        }
    }
    owners.into_iter().collect()
}

/// Whether the block `block` of `part` surely takes the marks that wait before it for a block:
/// a paragraph with a run of text among its children, or a table whose first cell starts with
/// such a paragraph. Other blocks may have no first run and pass the marks on.
fn takes_marks(part: &XmlPart, block: NodeKey) -> bool {
    let first = |at: NodeKey| {
        part.children(at)
            .find(|node| part.name(*node).is_some() && !part.is(*node, W, "tcPr"))
    };
    let paragraph = if part.is(block, W, "tbl") {
        let row = part.children(block).find(|node| part.is(*node, W, "tr"));
        let cell = row.and_then(|row| part.children(row).find(|node| part.is(*node, W, "tc")));
        cell.and_then(first)
    } else {
        Some(block)
    };
    paragraph.is_some_and(|paragraph| {
        part.is(paragraph, W, "p")
            && part.children(paragraph).any(|run| {
                part.is(run, W, "r") && part.children(run).any(|node| part.is(node, W, "t"))
            })
    })
}

/// Whether a change of `changes` removed a child of a body that the reader reads as a tree,
/// whose blocks come from its children as `windows` says, that gave none of the blocks: its
/// place among the children is lost, and the body is read again whole.
fn removes_child(windows: &Windows, changes: &ChangeSet) -> bool {
    let Some(states) = &windows.states else {
        return false;
    };
    changes.blocks.iter().any(|change| match change {
        BlockChange::Removed { node } => states.knows(*node) && !windows.gave_block(*node),
        _ => false,
    })
}

/// Whether `node` or an element within it is a tracked change, an element of
/// [`CROSS_BLOCK_ELEMENTS`] or a VML shape type, which the reader of a body that it reads one
/// child at a time does not read.
fn holds_context(part: &XmlPart, node: NodeKey) -> bool {
    let mut stack = vec![node];
    while let Some(at) = stack.pop() {
        let Some(name) = part.name(at) else {
            continue;
        };
        let word = name.namespace == Some(W);
        let local = name.local;
        if local == "shapetype"
            || (word
                && (crate::revisions::TRACKED.contains(&local)
                    || CROSS_BLOCK_ELEMENTS.contains(&local)))
        {
            return true;
        }
        stack.extend(part.children(at));
    }
    false
}

/// Gives each paragraph of `blocks` that the reader read from the element of a paragraph of
/// `old` that paragraph's identity, so that the layout knows it as the same paragraph.
fn keep_identities(part: &XmlPart, old: &[Block], blocks: &mut [Block]) {
    let ids: HashMap<NodeKey, ParagraphId> = all_paragraphs(old)
        .into_iter()
        .filter_map(|paragraph| Some((paragraph.source.key(part)?, paragraph.id)))
        .collect();
    for paragraph in paragraphs_mut(blocks) {
        if let Some(id) = paragraph.source.key(part).and_then(|key| ids.get(&key)) {
            paragraph.id = *id;
        }
    }
}
