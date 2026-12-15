//! The layout engine as the source host of an editor session (**Layout host**): each
//! transaction, undo and redo of the session runs on the engine's source and is laid out as it
//! commits, and the host keeps the engine's updates of the pages and the change sets of the
//! commits until the editor takes them to draw the pages again.

use std::sync::Arc;

use f_office::transaction::{ChangeSet, Commit, Edit, EditRange, HistoryMode, SourceDocument};
use f_office::{
    ArtPictures, EditFailure, EditableLayoutEngine, FontDatabase, IncrementalEditUpdate,
};

use super::SourceHost;

/// The layout engine as the source host of an editor session, with the fonts and the art
/// pictures that it lays out with.
#[derive(Debug)]
pub struct LayoutHost {
    engine: EditableLayoutEngine,
    fonts: FontDatabase,
    art: ArtPictures,
    /// The engine's updates of the pages since the editor last took them, in their order.
    updates: Vec<IncrementalEditUpdate>,
    /// What the commits since the editor last took them changed, in their order.
    changes: Vec<Arc<ChangeSet>>,
}

impl LayoutHost {
    /// The host of the source of the document that `engine` laid out with `fonts` and `art`.
    #[must_use]
    pub const fn new(engine: EditableLayoutEngine, fonts: FontDatabase, art: ArtPictures) -> Self {
        Self {
            engine,
            fonts,
            art,
            updates: Vec::new(),
            changes: Vec::new(),
        }
    }

    /// The layout engine.
    #[must_use]
    pub const fn engine(&self) -> &EditableLayoutEngine {
        &self.engine
    }

    /// The layout engine with the fonts and the art pictures that it lays out with, for the
    /// layout's own work, such as the reflow of the paragraphs that wait for their layout. An
    /// edit of the engine's blocks that does not go through the source leaves the source, and
    /// the engine then takes no more transactions.
    pub fn engine_mut(&mut self) -> (&mut EditableLayoutEngine, (&FontDatabase, &ArtPictures)) {
        (&mut self.engine, (&self.fonts, &self.art))
    }

    /// The fonts that the engine lays out with, as the caller gave them.
    #[must_use]
    pub const fn fonts(&self) -> &FontDatabase {
        &self.fonts
    }

    /// The fonts that the engine lays out with, for the caller to add faces to; the engine lays
    /// out with the faces that it adds from its next layout on, and a layout of the whole
    /// document with them ([`EditableLayoutEngine::relayout_with_fonts`]) shows them at once.
    pub const fn fonts_mut(&mut self) -> &mut FontDatabase {
        &mut self.fonts
    }

    /// Keeps `update`, an update of the pages by the layout's own work, after the updates
    /// before it.
    pub fn keep_update(&mut self, update: IncrementalEditUpdate) {
        self.updates.push(update);
    }

    /// The engine's updates of the pages since the editor last took them, in their order.
    #[must_use]
    pub fn updates(&self) -> &[IncrementalEditUpdate] {
        &self.updates
    }

    /// Takes the engine's updates of the pages since the editor last took them, in their
    /// order.
    pub fn take_updates(&mut self) -> Vec<IncrementalEditUpdate> {
        std::mem::take(&mut self.updates)
    }

    /// Takes what the commits since the editor last took them changed, in their order: those
    /// of the transactions, undos and redos, and of the changes of the composition, that the
    /// engine laid out.
    pub fn take_changes(&mut self) -> Vec<Arc<ChangeSet>> {
        std::mem::take(&mut self.changes)
    }

    /// Keeps the update of a step of the source's history or of the end of its composition,
    /// when there was one, and what it changed.
    fn keep_step(&mut self, step: Option<(Commit, IncrementalEditUpdate)>) -> Option<Commit> {
        step.map(|(commit, update)| {
            self.keep_commit(&commit, update);
            commit
        })
    }

    /// Keeps the engine's `update` of the pages after `commit`, and what `commit` changed.
    fn keep_commit(&mut self, commit: &Commit, update: IncrementalEditUpdate) {
        self.updates.push(update);
        self.changes.push(Arc::clone(&commit.changes));
    }
}

impl SourceHost for LayoutHost {
    type Failure = EditFailure;

    fn source(&self) -> &SourceDocument {
        self.engine.source()
    }

    fn apply(
        &mut self,
        edits: &[Edit],
        selection: Option<EditRange>,
        mode: HistoryMode,
    ) -> Result<Commit, EditFailure> {
        let (commit, update) =
            self.engine
                .edit(edits, (selection, mode), (&self.fonts, &self.art))?;
        self.keep_commit(&commit, update);
        Ok(commit)
    }

    fn undo(&mut self) -> Result<Option<Commit>, EditFailure> {
        let step = self.engine.undo((&self.fonts, &self.art))?;
        Ok(self.keep_step(step))
    }

    fn redo(&mut self) -> Result<Option<Commit>, EditFailure> {
        let step = self.engine.redo((&self.fonts, &self.art))?;
        Ok(self.keep_step(step))
    }

    fn compose(&mut self, edits: &[Edit]) -> Result<Commit, EditFailure> {
        let (commit, update) = self.engine.compose(edits, (&self.fonts, &self.art))?;
        self.keep_commit(&commit, update);
        Ok(commit)
    }

    fn end_composition(&mut self) -> Result<Option<Commit>, EditFailure> {
        let step = self.engine.end_composition((&self.fonts, &self.art))?;
        Ok(self.keep_step(step))
    }
}
