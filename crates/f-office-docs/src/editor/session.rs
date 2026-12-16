//! The editor session (**Editor session**): the selection, the formatting that the next typed
//! text takes, the composition of an input method, Format Painter, Find and Replace and the
//! state of the view, around the one editable source of the document that its host owns. Each
//! command that changes the document is one transaction of the source, and undo and redo are
//! the source's own history.
//!
//! It takes no lock, so that it runs on `wasm32` as it runs natively.

mod clipboard;
mod find;
mod format;
mod insert;
mod text;

use std::fmt;
use std::sync::Arc;

use f_office::transaction::{
    Affinity, BlockChange, ChangeSet, Commit, Edit, EditPosition, EditRange, FindQuery,
    HistoryMode, NodeKey, RunProperty, SelectionFormat, SourceDocument, VersionId, WordCount,
};
use f_office::{
    BlankDocument, BlankError, Limits, Options, PreparedDocument, WriteError, blank_document,
};

use super::commands::{
    BORDER_PEN_WIDTHS, CommandOutcome, EditorCommand, EditorViewState, ImeComposition, UiDialog,
};
use super::{EditRefusal, Selection, SourceHost};

/// Whether `changes` changed the content of its story: its text, or the elements that it added
/// or removed, not only the look or the properties of the elements that stay.
fn changes_content(changes: &ChangeSet) -> bool {
    !changes.text.is_empty()
        || changes
            .blocks
            .iter()
            .any(|change| !matches!(change, BlockChange::Changed { .. }))
}

/// Why an editor session could not open a document.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OpenError {
    /// The blank document could not be made.
    Blank(BlankError),
    /// The document could not be read.
    Read(f_office::Error),
    /// The document's body holds no paragraph where the caret can stand.
    NoBody,
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Blank(error) => write!(f, "the blank document could not be made: {error}"),
            Self::Read(error) => write!(f, "the document could not be read: {error}"),
            Self::NoBody => f.write_str("the document's body holds no paragraph"),
        }
    }
}

impl std::error::Error for OpenError {}

/// What Find and Replace holds while its bar is open: the query, the ranges of its matches in
/// the current version, in reading order, and the match that the selection holds.
#[derive(Clone, Debug, Default)]
struct Find {
    query: Option<FindQuery>,
    matches: Vec<EditRange>,
    current: Option<usize>,
}

/// The formatting that Format Painter copied: the place whose formatting it copies, kept in
/// step with each transaction, and the formatting that text typed there would have taken on
/// top of it.
#[derive(Clone, Debug)]
struct Painter {
    from: EditPosition,
    pending: Vec<RunProperty>,
}

/// What the session holds while an input method composes: the composition that the source
/// shows over its committed version, the committed text that it replaces, and the selection
/// when it started.
#[derive(Clone, Debug)]
struct Composing {
    /// The composition, with its range in the version that shows it.
    shown: ImeComposition,
    /// The range of the committed version that the composition replaces.
    replaced: EditRange,
    /// The selection when the composition started: its cancel gives it back, and its commit's
    /// step of the history keeps it as the selection before the step.
    selection_before: Selection,
}

/// An editor session on the document whose source `H` owns.
#[derive(Debug)]
pub struct EditorSession<H = SourceDocument> {
    host: H,
    /// The package that the source was read from, which a save writes again with the changed
    /// parts.
    original: Arc<[u8]>,
    selection: Selection,
    /// The formatting that the next text typed at the caret takes on top of the formatting
    /// there: what the formatting commands set while the selection was a caret.
    pending: Vec<RunProperty>,
    painter: Option<Painter>,
    composing: Option<Composing>,
    /// The caret after the last typed text and the version that its transaction made, which the
    /// next typed text there joins in one step of the history.
    typing: Option<(EditPosition, VersionId)>,
    find: Find,
    view_state: EditorViewState,
    last_refusal: Option<EditRefusal>,
    /// Whether the last command scrolls the view to the selection's focus
    /// ([`Self::focus_scroll`]).
    focus_scroll: bool,
    /// Whether a transaction of the command that runs changed the content of the document.
    content_changed: bool,
    revision: u64,
}

impl EditorSession<SourceDocument> {
    /// A session on the source of the DOCX file `bytes`, which is its own host.
    ///
    /// # Errors
    ///
    /// Returns [`OpenError::Read`] when the file cannot be read, and [`OpenError::NoBody`] when
    /// its body holds no paragraph.
    pub fn from_docx_bytes(bytes: &[u8]) -> Result<Self, OpenError> {
        let source = PreparedDocument::open(bytes, &Options::default())
            .and_then(|prepared| prepared.source_document())
            .map_err(OpenError::Read)?;
        Self::new(source, bytes).map_err(|_| OpenError::NoBody)
    }

    /// A session on a new blank document.
    ///
    /// # Errors
    ///
    /// Returns [`OpenError::Blank`] when the blank document cannot be made, and the errors of
    /// [`Self::from_docx_bytes`].
    pub fn blank() -> Result<Self, OpenError> {
        let bytes = blank_document(&BlankDocument::default()).map_err(OpenError::Blank)?;
        Self::from_docx_bytes(&bytes)
    }
}

impl<H: SourceHost> EditorSession<H> {
    /// A session on the source that `host` owns, read from the package `original`, with the
    /// caret at the start of its body.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal::InvalidPosition`] when the body holds no paragraph.
    pub fn new(host: H, original: impl Into<Arc<[u8]>>) -> Result<Self, EditRefusal> {
        let start = host.source().start().ok_or(EditRefusal::InvalidPosition)?;
        Ok(Self {
            host,
            original: original.into(),
            selection: Selection::caret(start),
            pending: Vec::new(),
            painter: None,
            composing: None,
            typing: None,
            find: Find::default(),
            view_state: EditorViewState::default(),
            last_refusal: None,
            focus_scroll: false,
            content_changed: false,
            revision: 0,
        })
    }

    /// The owner of the source.
    #[must_use]
    pub const fn host(&self) -> &H {
        &self.host
    }

    /// The owner of the source, for what it does besides the session's transactions, such as
    /// laying out pages. A transaction made through it moves no place of the session.
    pub const fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    /// The current version of the source.
    #[must_use]
    pub fn source(&self) -> &SourceDocument {
        self.host.source()
    }

    /// The session's revision, which rises with each transaction, undo and redo.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// The caret or the selection.
    #[must_use]
    pub const fn selection(&self) -> Selection {
        self.selection
    }

    /// The text of the selection, in the order of the text.
    #[must_use]
    pub fn selection_range(&self) -> EditRange {
        self.selection.range(self.source())
    }

    /// The composition of the input method, while one is open.
    #[must_use]
    pub const fn ime_composition(&self) -> Option<&ImeComposition> {
        match &self.composing {
            Some(composing) => Some(&composing.shown),
            None => None,
        }
    }

    /// The state of the view: rulers, marks, chrome, zoom, theme, unit and the open dialog.
    #[must_use]
    pub const fn view_state(&self) -> &EditorViewState {
        &self.view_state
    }

    /// Whether the view scrolls to the selection's focus after the last command, and lays out
    /// the paragraphs that wait through it first (**focus scroll**): the command moved the
    /// selection, other than Select All, or changed the content of the document, its text or the
    /// paragraphs and tables that it added or removed, also when the selection stayed. Select
    /// All, a command of the view, a command that only changed the look or the properties of
    /// what stays, and the undo or redo of such a command keep the view where it stands, so
    /// that a change of the look of the whole document lays out no page past the viewport.
    #[must_use]
    pub const fn focus_scroll(&self) -> bool {
        self.focus_scroll
    }

    /// Why the last refused command changed nothing, for the editor's notice.
    #[must_use]
    pub const fn last_refusal(&self) -> Option<&EditRefusal> {
        self.last_refusal.as_ref()
    }

    /// Forgets the last refusal, as the notice of it closes.
    pub fn clear_last_refusal(&mut self) {
        self.last_refusal = None;
    }

    /// Whether a transaction is left to undo.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.source().can_undo()
    }

    /// Whether an undone transaction is left to redo.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.source().can_redo()
    }

    /// Whether Format Painter holds formatting for [`EditorCommand::PasteFormatting`].
    #[must_use]
    pub const fn has_copied_formatting(&self) -> bool {
        self.painter.is_some()
    }

    /// Whether Format Painter waits to paint the next selection once.
    #[must_use]
    pub const fn is_paint_format_active(&self) -> bool {
        self.view_state.paint_format_active
    }

    /// The matches of Find in the current version, in reading order.
    #[must_use]
    pub fn find_matches(&self) -> &[EditRange] {
        &self.find.matches
    }

    /// The index in [`Self::find_matches`] of the match that the selection holds.
    #[must_use]
    pub const fn current_match_index(&self) -> Option<usize> {
        self.find.current
    }

    /// Ends the step of the history that typed text joins, so that the next typed text starts
    /// a new one.
    pub fn break_undo_coalescing(&mut self) {
        self.typing = None;
    }

    /// The formatting at the caret or of the selection, with the formatting that the next typed
    /// text takes at a caret on top of it; the defaults for a selection that the source does not
    /// read.
    #[must_use]
    pub fn selection_format(&self) -> SelectionFormat {
        let mut shown = self
            .source()
            .selection_format(self.selection_range())
            .unwrap_or_default();
        format::overlay(&mut shown, &self.pending);
        shown
    }

    /// The counts of the selection's words and characters, or of the whole body at a caret,
    /// which reads the text of every paragraph of the body.
    #[must_use]
    pub fn word_count(&self) -> WordCount {
        self.source().word_count(Some(self.selection_range()))
    }

    /// The text that the Insert Link popover shows first: the selected text, or the word at
    /// the caret, or nothing.
    #[must_use]
    pub fn link_text(&self) -> String {
        if !self.selection.is_collapsed() {
            return self
                .source()
                .plain_text(Some(self.selection_range()))
                .replace('\n', " ");
        }
        let caret = self.selection.focus;
        let Ok(text) = self.paragraph_text(caret.paragraph) else {
            return String::new();
        };
        let (left, right) = super::words::word_sides(&text, caret.offset);
        if !left && !right {
            return String::new();
        }
        let word = super::words::word_at(&text, caret.offset);
        text.get(word).unwrap_or_default().to_owned()
    }

    /// The DOCX file of the current version: the package that the session opened, with the
    /// main part and the parts that the transactions changed or added.
    ///
    /// # Errors
    ///
    /// Returns the package writer's error when the package cannot be written.
    pub fn to_docx_bytes(&self) -> Result<Vec<u8>, WriteError> {
        self.source()
            .write_package(&self.original, &Limits::default())
    }

    /// Inserts a table of `rows` by `cols` at the selection, with the caret in its first cell.
    ///
    /// # Errors
    ///
    /// Returns the refusal of [`EditorCommand::InsertTable`].
    pub fn insert_table(&mut self, rows: usize, cols: usize) -> Result<(), EditRefusal> {
        self.dispatch(EditorCommand::InsertTable { rows, cols })
            .map(|_| ())
    }

    /// Inserts the picture of the PNG, JPEG, GIF, WebP or SVG file `bytes` at the selection.
    ///
    /// # Errors
    ///
    /// Returns the refusal of [`EditorCommand::InsertImage`].
    pub fn insert_image(
        &mut self,
        bytes: Vec<u8>,
        filename: Option<String>,
    ) -> Result<(), EditRefusal> {
        self.dispatch(EditorCommand::InsertImage { bytes, filename })
            .map(|_| ())
    }

    /// Runs `cmd` when the session's revision is `expected_revision`.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal::RevisionMismatch`] for another revision, and the refusal of
    /// `cmd`.
    pub fn dispatch_with_revision(
        &mut self,
        expected_revision: u64,
        cmd: EditorCommand,
    ) -> Result<CommandOutcome, EditRefusal> {
        if self.revision != expected_revision {
            let refusal = EditRefusal::RevisionMismatch {
                expected: expected_revision,
                actual: self.revision,
            };
            self.last_refusal = Some(refusal.clone());
            return Err(refusal);
        }
        self.dispatch(cmd)
    }

    /// Runs `cmd`. A command that changes the document is one transaction of the source, and
    /// a refused one changes nothing.
    ///
    /// # Errors
    ///
    /// Returns why the command changed nothing.
    pub fn dispatch(&mut self, cmd: EditorCommand) -> Result<CommandOutcome, EditRefusal> {
        let before = self.selection;
        let select_all = matches!(cmd, EditorCommand::SelectAll);
        self.content_changed = false;
        let result = self.dispatch_inner(cmd);
        self.focus_scroll =
            result.is_ok() && (self.content_changed || (self.selection != before && !select_all));
        if let Err(refusal) = &result
            && !matches!(
                refusal,
                EditRefusal::NothingToUndo | EditRefusal::NothingToRedo
            )
        {
            self.last_refusal = Some(refusal.clone());
        }
        result
    }

    /// Runs `cmd`. A command that reads or changes the document or the selection, other than
    /// the composition's own, first commits an open composition, as an input method does when
    /// the user clicks or types elsewhere; a command of the view keeps it.
    fn dispatch_inner(&mut self, cmd: EditorCommand) -> Result<CommandOutcome, EditRefusal> {
        if leaves_to_view(&cmd) {
            return Ok(self.dispatch_view(&cmd));
        }
        let typing = self.typing.take();
        if !text::composes(&cmd)
            && let Some(composing) = &self.composing
        {
            let text = composing.shown.text.clone();
            self.end_composition(&text)?;
        }
        match cmd {
            EditorCommand::Undo => self.undo(),
            EditorCommand::Redo => self.redo(),
            EditorCommand::SaveNow => Ok(CommandOutcome::SaveRequested),
            EditorCommand::InsertText(text) => self.type_text(&text, typing),
            cmd if clipboard::handles(&cmd) => self.dispatch_clipboard(cmd),
            cmd if find::handles(&cmd) => self.dispatch_find(cmd),
            cmd if text::handles(&cmd) => self.dispatch_text(cmd),
            cmd if format::handles(&cmd) => self.dispatch_format(cmd),
            cmd => self.dispatch_insert(cmd),
        }
    }

    fn dispatch_view(&mut self, cmd: &EditorCommand) -> CommandOutcome {
        let view = &mut self.view_state;
        match *cmd {
            EditorCommand::ToggleRuler => view.show_ruler = !view.show_ruler,
            EditorCommand::ToggleFormattingMarks => {
                view.show_formatting_marks = !view.show_formatting_marks;
            }
            EditorCommand::ToggleCompactChrome => view.compact_chrome = !view.compact_chrome,
            EditorCommand::ToggleWordCountPill => {
                view.show_word_count_pill = !view.show_word_count_pill;
            }
            EditorCommand::SetZoom(zoom) => view.zoom = zoom,
            EditorCommand::SetTheme(theme) => view.theme = theme,
            EditorCommand::SetMeasurementUnit(unit) => view.unit = unit,
            EditorCommand::SetBorderPenStyle(style) => view.border_pen.style = style,
            EditorCommand::SetBorderPenWidth(width) if BORDER_PEN_WIDTHS.contains(&width) => {
                view.border_pen.width_eighth_points = width;
            }
            EditorCommand::SetBorderPenColor(color) => view.border_pen.color = color,
            EditorCommand::FocusTitle => view.active_dialog = Some(UiDialog::FocusTitle),
            EditorCommand::OpenPageSetup => view.active_dialog = Some(UiDialog::PageSetup),
            EditorCommand::OpenFind => view.active_dialog = Some(UiDialog::Find),
            EditorCommand::OpenReplace => view.active_dialog = Some(UiDialog::FindAndReplace),
            EditorCommand::OpenLinkPopover => view.active_dialog = Some(UiDialog::LinkPopover),
            EditorCommand::OpenInsertTable => view.active_dialog = Some(UiDialog::InsertTable),
            EditorCommand::OpenTableProperties => {
                view.active_dialog = Some(UiDialog::TableProperties);
            }
            EditorCommand::OpenIndentation => view.active_dialog = Some(UiDialog::Indentation),
            EditorCommand::OpenSpacing => view.active_dialog = Some(UiDialog::CustomSpacing),
            EditorCommand::OpenWordCount => view.active_dialog = Some(UiDialog::WordCount),
            EditorCommand::OpenMenuSearch => view.active_dialog = Some(UiDialog::MenuSearch),
            EditorCommand::OpenShortcuts => {
                view.active_dialog = Some(UiDialog::KeyboardShortcuts);
            }
            EditorCommand::CloseDialog => view.active_dialog = None,
            _ => return CommandOutcome::NoOp,
        }
        CommandOutcome::ViewUpdated
    }

    /// Makes the version before the last transaction current again, with the selection before
    /// it.
    fn undo(&mut self) -> Result<CommandOutcome, EditRefusal> {
        let commit = self
            .host
            .undo()
            .map_err(Into::into)?
            .ok_or(EditRefusal::NothingToUndo)?;
        self.after_history(&commit);
        Ok(self.changed())
    }

    /// Makes the version after the last undone transaction current again, with the selection
    /// after it.
    fn redo(&mut self) -> Result<CommandOutcome, EditRefusal> {
        let commit = self
            .host
            .redo()
            .map_err(Into::into)?
            .ok_or(EditRefusal::NothingToRedo)?;
        self.after_history(&commit);
        Ok(self.changed())
    }

    /// Takes the selection of an undo or a redo, and drops what the selection held.
    fn after_history(&mut self, commit: &Commit) {
        self.follow(commit);
        if let Some(selection) = commit.selection {
            self.selection = Selection::of(selection);
        }
        self.pending.clear();
    }

    /// Runs `edits` as one transaction with the selection before it, recorded in the history
    /// as `mode` says, and moves the session's places with it; the selection maps through it.
    fn commit(&mut self, edits: &[Edit], mode: HistoryMode) -> Result<Commit, EditRefusal> {
        let before = self.selection_range();
        let commit = self
            .host
            .apply(edits, Some(before), mode)
            .map_err(Into::into)?;
        self.follow(&commit);
        self.selection = Selection::new(
            commit.positions.map(self.selection.anchor),
            commit.positions.map(self.selection.focus),
        );
        Ok(commit)
    }

    /// Runs `edits` as one new transaction and puts the caret where it ends.
    fn commit_to_caret(&mut self, edits: &[Edit]) -> Result<CommandOutcome, EditRefusal> {
        let commit = self.commit(edits, HistoryMode::New)?;
        self.caret_after(&commit);
        Ok(self.changed())
    }

    /// Puts the caret at the end of the selection that `commit` leaves.
    fn caret_after(&mut self, commit: &Commit) {
        if let Some(selection) = commit.selection {
            self.selection = Selection::caret(selection.end);
        }
    }

    /// Moves the places that the session keeps through `commit`, and counts a revision.
    fn follow(&mut self, commit: &Commit) {
        self.revision += 1;
        self.content_changed |= changes_content(&commit.changes);
        if let Some(painter) = &mut self.painter {
            painter.from = commit.positions.map(painter.from);
        }
        for found in &mut self.find.matches {
            *found = commit.positions.map_range(*found);
        }
    }

    /// The outcome of a command that changed the document.
    const fn changed(&self) -> CommandOutcome {
        CommandOutcome::DocumentChanged {
            revision: self.revision,
        }
    }

    /// The text of `paragraph` in the current version.
    fn paragraph_text(&self, paragraph: NodeKey) -> Result<String, EditRefusal> {
        Ok(self.source().text(paragraph)?.text().to_owned())
    }
}

/// The range of the text that edits made at `range` put in its place: from its start, which
/// stays where it is, to its end, which moves past the new text.
const fn inserted(range: EditRange) -> EditRange {
    EditRange::new(
        EditPosition::new(range.start.paragraph, range.start.offset, Affinity::Before),
        EditPosition::new(range.end.paragraph, range.end.offset, Affinity::After),
    )
}

/// Whether the session leaves `cmd` to the state of its view or to the editor's view
/// ([`EditorSession::dispatch_view`]): it reads and changes neither the document nor the
/// selection.
const fn leaves_to_view(cmd: &EditorCommand) -> bool {
    !(matches!(
        cmd,
        EditorCommand::Undo
            | EditorCommand::Redo
            | EditorCommand::SaveNow
            | EditorCommand::InsertText(_)
    ) || clipboard::handles(cmd)
        || find::handles(cmd)
        || text::handles(cmd)
        || format::handles(cmd)
        || insert::handles(cmd))
}

/// Whether `range` holds no text.
fn is_empty(range: EditRange) -> bool {
    range.start.paragraph == range.end.paragraph && range.start.offset == range.end.offset
}
