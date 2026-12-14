//! Stateful single-threaded [`EditorSession`] owning an [`EditableDoc`], selection, IME state,
//! cross-story undo/redo, find state, view state, and typed command dispatch.
//!
//! Uses zero blocking locks (`Mutex`/`RwLock`/`Atomics.wait`) so it is safe on `wasm32`.

use std::cell::Cell;
use std::collections::VecDeque;

use f_office::TextStory;
use f_office::editable::{
    BreakKind, BulletChoice, ClipboardPayload, DocPosition, DocRange, DocUndoDraft, DocUndoPatch,
    EditRefusal, EditableDoc, EditableError, FindMatch, FindQuery, ListKind, NumberingChoice,
    PaginationFlag, ParagraphProps, RunProps, SelectionFormat, StoryId, TabStop, TriState,
    VerticalAlign, WordCount,
};

use crate::{StoryOffset, TextPlace, TextRange};

use super::commands::{CommandOutcome, EditorCommand, EditorViewState, ImeComposition, UiDialog};

/// Maximum number of undo steps retained in memory.
const MAX_UNDO_STEPS: usize = 256;

/// Word's standard font size ladder in half-points (8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 26,
/// 28, 36, 48, 72 pt).
const WORD_FONT_SIZES_HALF_PT: [u32; 16] = [
    16, 18, 20, 22, 24, 28, 32, 36, 40, 44, 48, 52, 56, 72, 96, 144,
];

/// Default font size in half-points (11 pt) when a run specifies no explicit size.
const DEFAULT_FONT_SIZE_HALF_PT: u32 = 22;

/// Coalescing anchor for contiguous typing runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TypingCoalesce {
    story: StoryId,
    node_id: f_office::editable::NodeId,
    end_offset: usize,
}

/// One reversible undo/redo entry across any story.
#[derive(Clone, Debug)]
struct HistoryEntry {
    patch: DocUndoPatch,
    selection: DocRange,
    coalesce: Option<TypingCoalesce>,
}

/// Pre-mutation undo draft pairing an [`EditableDoc`] capture with the prior selection.
#[derive(Clone, Debug)]
struct UndoDraft {
    doc_draft: DocUndoDraft,
    selection: DocRange,
}

/// Single-threaded document editing session mediating all typed commands and queries.
#[derive(Clone, Debug)]
pub struct EditorSession {
    doc: EditableDoc,
    selection: DocRange,
    pending_format: Option<RunProps>,
    ime: Option<ImeComposition>,
    undo_stack: VecDeque<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
    find_query: Option<FindQuery>,
    find_matches: Vec<FindMatch>,
    current_match: Option<usize>,
    view_state: EditorViewState,
    last_refusal: Option<EditRefusal>,
    revision: u64,
    cached_doc_word_count: Cell<Option<(u64, WordCount)>>,
}

impl EditorSession {
    /// Creates an [`EditorSession`] from an already-parsed [`EditableDoc`].
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal::InvalidPosition`] if the document has no editable body paragraph.
    pub fn new(doc: EditableDoc) -> Result<Self, EditRefusal> {
        let start = doc
            .start_position(StoryId::Body)
            .ok_or(EditRefusal::InvalidPosition)?;
        let revision = doc.revision();
        Ok(Self {
            doc,
            selection: DocRange::collapsed(start),
            pending_format: None,
            ime: None,
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            find_query: None,
            find_matches: Vec::new(),
            current_match: None,
            view_state: EditorViewState::default(),
            last_refusal: None,
            revision,
            cached_doc_word_count: Cell::new(None),
        })
    }

    /// Creates a new session backed by a blank DOCX document.
    ///
    /// # Errors
    ///
    /// Returns [`EditableError`] if the blank DOCX package cannot be built.
    pub fn blank() -> Result<Self, EditableError> {
        let doc = EditableDoc::blank()?;
        Self::new(doc).map_err(|_| EditableError::NoBody)
    }

    /// Opens existing DOCX bytes into a live [`EditorSession`].
    ///
    /// # Errors
    ///
    /// Returns [`EditableError`] if the DOCX package cannot be opened.
    pub fn from_docx_bytes(bytes: &[u8]) -> Result<Self, EditableError> {
        let doc = EditableDoc::from_docx_bytes(bytes)?;
        Self::new(doc).map_err(|_| EditableError::NoBody)
    }

    /// Underlying [`EditableDoc`] reference.
    #[must_use]
    pub const fn doc(&self) -> &EditableDoc {
        &self.doc
    }

    /// Current monotonically increasing session revision (advances on edits, undo, and redo).
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Active caret or selection range.
    #[must_use]
    pub const fn selection(&self) -> DocRange {
        self.selection
    }

    /// Active transient IME composition, if any.
    #[must_use]
    pub const fn ime_composition(&self) -> Option<&ImeComposition> {
        self.ime.as_ref()
    }

    /// Active view state (ruler, formatting marks, compact chrome, zoom, theme, active dialog).
    #[must_use]
    pub const fn view_state(&self) -> &EditorViewState {
        &self.view_state
    }

    /// Last refusal produced by a rejected command (for refusal toast display).
    #[must_use]
    pub const fn last_refusal(&self) -> Option<&EditRefusal> {
        self.last_refusal.as_ref()
    }

    /// Clears the stored last refusal (e.g., after a refusal toast expires).
    pub fn clear_last_refusal(&mut self) {
        self.last_refusal = None;
    }

    /// Whether an undo step is available.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Whether a redo step is available.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Active search matches across stories.
    #[must_use]
    pub fn find_matches(&self) -> &[FindMatch] {
        &self.find_matches
    }

    /// Zero-based index of the active search match inside [`Self::find_matches`].
    #[must_use]
    pub const fn current_match_index(&self) -> Option<usize> {
        self.current_match
    }

    /// Breaks typing undo coalescing so the next keystroke starts a fresh undo step.
    pub fn break_undo_coalescing(&mut self) {
        if let Some(last) = self.undo_stack.back_mut() {
            last.coalesce = None;
        }
    }

    /// Resolved [`SelectionFormat`] at the caret or across the selection, reflecting pending format.
    #[must_use]
    pub fn selection_format(&self) -> SelectionFormat {
        let mut fmt = self
            .doc
            .selection_format(self.selection)
            .unwrap_or_default();
        if self.selection.is_collapsed()
            && let Some(pending) = &self.pending_format
        {
            overlay_pending_format(&mut fmt, pending);
        }
        fmt
    }

    /// Word and character counts for the active selection (if non-collapsed) or whole body.
    #[must_use]
    pub fn word_count(&self) -> WordCount {
        if self.selection.is_collapsed() {
            return self.document_word_count();
        }
        self.doc.word_count(Some(self.selection))
    }

    /// Word and character counts for the entire document body (cached per revision).
    #[must_use]
    pub fn document_word_count(&self) -> WordCount {
        if let Some((rev, count)) = self.cached_doc_word_count.get()
            && rev == self.revision
        {
            return count;
        }
        let count = self.doc.word_count(None);
        self.cached_doc_word_count.set(Some((self.revision, count)));
        count
    }

    /// Initial display text for the Insert/Edit Link popover: the selected plain text when the
    /// selection is non-collapsed, otherwise the word surrounding the caret (or empty string).
    #[must_use]
    pub fn link_text(&self) -> String {
        if !self.selection.is_collapsed() {
            return self
                .doc
                .export_clipboard(self.selection)
                .map_or_default(|c| c.plain_text.replace("\r\n", " "));
        }
        let pos = self.selection.focus;
        let Some(para) = self.doc.paragraph(pos.story, pos.node_id) else {
            return String::new();
        };
        let text = para.plain_text();
        let left_word = text
            .get(..pos.offset)
            .and_then(|s| s.chars().next_back())
            .is_some_and(char::is_alphanumeric);
        let right_word = text
            .get(pos.offset..)
            .and_then(|s| s.chars().next())
            .is_some_and(char::is_alphanumeric);
        if !left_word && !right_word {
            return String::new();
        }
        let start = word_start_at(&text, pos.offset);
        let end = word_end_at(&text, pos.offset);
        text.get(start..end).unwrap_or("").to_owned()
    }

    /// Serializes the live document to DOCX bytes with lossless selective passthrough.
    ///
    /// Uncommitted IME pre-edit text is intentionally excluded from saved document bytes.
    ///
    /// # Errors
    ///
    /// Returns [`EditableError`] if package splicing fails.
    pub fn to_docx_bytes(&self) -> Result<Vec<u8>, EditableError> {
        self.doc.to_docx_bytes()
    }

    /// Serializes a display-only DOCX snapshot that splices any active [`ImeComposition`] pre-edit
    /// text inline at its `replace_range`, without recording an undo entry or bumping `revision`.
    ///
    /// When no IME composition is active, returns [`Self::to_docx_bytes`].
    ///
    /// # Errors
    ///
    /// Returns [`EditableError`] if package splicing fails.
    pub fn display_docx_bytes(&self) -> Result<Vec<u8>, EditableError> {
        let Some(display_doc) = self.build_display_doc() else {
            return self.doc.to_docx_bytes();
        };
        display_doc.to_docx_bytes()
    }

    /// Serializes a single paragraph's `<w:p>...</w:p>` XML for live display, including any active
    /// IME pre-edit text spliced at its `replace_range` without mutating document state or undo.
    #[must_use]
    pub fn display_paragraph_xml(
        &self,
        story: StoryId,
        id: f_office::editable::NodeId,
    ) -> Option<String> {
        if let Some(display_doc) = self.build_display_doc() {
            return display_doc.serialize_paragraph_xml(story, id);
        }
        self.doc.serialize_paragraph_xml(story, id)
    }

    /// Returns the [`DocRange`] covered by active IME pre-edit text inside the display document
    /// produced by [`Self::display_docx_bytes`], for drawing composition underlines.
    #[must_use]
    pub fn ime_display_range(&self) -> Option<DocRange> {
        let ime = self.ime.as_ref()?;
        let start = self.ordered_range_start(ime.replace_range);
        let end = DocPosition::new(start.story, start.node_id, start.offset + ime.text.len());
        Some(DocRange::new(start, end))
    }

    /// Returns the viewer [`TextRange`] covered by active IME pre-edit text inside the display
    /// document, ready to pass straight to [`crate::Viewer::range_boxes`].
    #[must_use]
    pub fn ime_display_text_range(&self) -> Option<TextRange> {
        let range = self.ime_display_range()?;
        let para_idx = self
            .doc
            .story_paragraph_index(range.anchor.story, range.anchor.node_id)?;
        let story = story_id_to_text_story(range.anchor.story);
        let start = StoryOffset {
            paragraph: para_idx,
            offset: u32::try_from(range.anchor.offset).unwrap_or(u32::MAX),
        };
        let end = StoryOffset {
            paragraph: para_idx,
            offset: u32::try_from(range.focus.offset).unwrap_or(u32::MAX),
        };
        Some(TextRange { story, start, end })
    }

    fn build_display_doc(&self) -> Option<EditableDoc> {
        let ime = self.ime.as_ref()?;
        let mut clone = self.doc.clone();
        // Never mark transient uncommitted IME pre-edit as a tracked revision.
        clone.set_track_changes(None);
        let override_props = self.effective_insert_props();
        let insert_at = if ime.replace_range.is_collapsed() {
            ime.replace_range.focus
        } else {
            clone.delete_range(ime.replace_range).ok()?
        };
        if !ime.text.is_empty() {
            clone
                .insert_text(insert_at, &ime.text, override_props.as_ref())
                .ok()?;
        }
        Some(clone)
    }

    fn ordered_range_start(&self, range: DocRange) -> DocPosition {
        if range.anchor.node_id == range.focus.node_id {
            return if range.anchor.offset <= range.focus.offset {
                range.anchor
            } else {
                range.focus
            };
        }
        let a_idx = self
            .doc
            .story_paragraph_index(range.anchor.story, range.anchor.node_id);
        let f_idx = self
            .doc
            .story_paragraph_index(range.focus.story, range.focus.node_id);
        match (a_idx, f_idx) {
            (Some(a), Some(f)) if f < a => range.focus,
            _ => range.anchor,
        }
    }

    /// Maps an [`EditableDoc`] [`DocPosition`] to a viewer [`TextPlace`] for [`crate::Viewer`],
    /// counting paragraphs in exact `Document::story_text` order (including table cell paragraphs),
    /// list-label prefixes, and per-opaque inline node rendered spans.
    #[must_use]
    pub fn doc_position_to_text_place(&self, pos: DocPosition) -> Option<TextPlace> {
        let para_idx = self.doc.story_paragraph_index(pos.story, pos.node_id)?;
        let offset = if let Some(para) = self.doc.paragraph(pos.story, pos.node_id) {
            let extra = self
                .ime
                .as_ref()
                .filter(|ime| {
                    ime.replace_range.anchor.story == pos.story
                        && (ime.replace_range.anchor.node_id == pos.node_id
                            || ime.replace_range.focus.node_id == pos.node_id)
                })
                .map_or(0, |ime| ime.text.len());
            let max_len = para.text_len().saturating_add(extra);
            let clamped = pos.offset.min(max_len);
            let prefix = self.doc.list_label_prefix_bytes(pos.story, pos.node_id);
            let viewer_off = para.doc_offset_to_viewer_offset(clamped);
            u32::try_from(prefix.saturating_add(viewer_off)).unwrap_or(u32::MAX)
        } else {
            let _ = self.doc.block(pos.story, pos.node_id)?;
            0
        };
        Some(TextPlace {
            story: story_id_to_text_story(pos.story),
            at: StoryOffset {
                paragraph: para_idx,
                offset,
            },
            line_end: false,
        })
    }

    /// Maps a viewer [`TextPlace`] back to a stable [`DocPosition`] inside [`EditableDoc`],
    /// accounting for table cell paragraphs, list-label prefixes, opaque inline node spans, and
    /// non-table opaque blocks (e.g. block-level locked SDTs).
    #[must_use]
    pub fn text_place_to_doc_position(&self, place: TextPlace) -> Option<DocPosition> {
        let story_id = self.resolve_story_id(place.story)?;
        if let Some(para) = self
            .doc
            .paragraph_at_story_index(story_id, place.at.paragraph)
        {
            let prefix = self.doc.list_label_prefix_bytes(story_id, para.id);
            let viewer_off = (place.at.offset as usize).saturating_sub(prefix);
            let offset = para.viewer_offset_to_doc_offset(viewer_off);
            return Some(DocPosition::new(story_id, para.id, offset));
        }
        match self
            .doc
            .block_at_story_index(story_id, place.at.paragraph)?
        {
            f_office::editable::BlockNode::Opaque(opaque) => {
                if opaque.kind == f_office::editable::OpaqueKind::Table {
                    return None;
                }
                Some(DocPosition::new(story_id, opaque.id, 0))
            }
            f_office::editable::BlockNode::Paragraph(_)
            | f_office::editable::BlockNode::Table(_) => None,
        }
    }

    /// Maps an [`EditableDoc`] [`DocRange`] to a viewer [`TextRange`].
    #[must_use]
    pub fn doc_range_to_text_range(&self, range: DocRange) -> Option<TextRange> {
        let a = self.doc_position_to_text_place(range.anchor)?;
        let b = self.doc_position_to_text_place(range.focus)?;
        TextRange::between(a, b)
    }

    /// Maps a viewer [`TextRange`] back to a [`DocRange`].
    #[must_use]
    pub fn text_range_to_doc_range(&self, range: TextRange) -> Option<DocRange> {
        let start = self.text_place_to_doc_position(TextPlace {
            story: range.story,
            at: range.start,
            line_end: false,
        })?;
        let end = self.text_place_to_doc_position(TextPlace {
            story: range.story,
            at: range.end,
            line_end: false,
        })?;
        Some(DocRange::new(start, end))
    }

    fn resolve_story_id(&self, story: TextStory) -> Option<StoryId> {
        let direct = text_story_to_story_id(story);
        if self.doc.story(direct).is_some() {
            return Some(direct);
        }
        match story {
            TextStory::Header { .. } => self
                .doc
                .story(StoryId::Header(0))
                .map(|_| StoryId::Header(0)),
            TextStory::Footer { .. } => self
                .doc
                .story(StoryId::Footer(0))
                .map(|_| StoryId::Footer(0)),
            _ => None,
        }
    }

    /// Inserts an editable `rows` x `cols` table at the current selection, moving the caret into
    /// cell `(0, 0)` and recording a single reversible `O(1)` undo step.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `rows` or `cols` is outside `1..=20`, the caret is outside the
    /// body or inside a table, or the selection covers an opaque construct.
    pub fn insert_table(&mut self, rows: usize, cols: usize) -> Result<(), EditRefusal> {
        self.dispatch(EditorCommand::InsertTable { rows, cols })
            .map(|_| ())
    }

    /// Dispatches `cmd` only if the current revision equals `expected_revision`.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal::RevisionMismatch`] or any refusal produced by `cmd`.
    pub fn dispatch_with_revision(
        &mut self,
        expected_revision: u64,
        cmd: EditorCommand,
    ) -> Result<CommandOutcome, EditRefusal> {
        if self.revision != expected_revision {
            let err = EditRefusal::RevisionMismatch {
                expected: expected_revision,
                actual: self.revision,
            };
            self.last_refusal = Some(err.clone());
            return Err(err);
        }
        self.dispatch(cmd)
    }

    /// Dispatches a typed [`EditorCommand`], validating before mutating and recording history.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] without mutating the document or undo stack when a command is
    /// refused (e.g., locked SDT, opaque node, invalid page setup).
    pub fn dispatch(&mut self, cmd: EditorCommand) -> Result<CommandOutcome, EditRefusal> {
        let result = self.dispatch_inner(cmd);
        if let Err(ref refusal) = result
            && !matches!(
                refusal,
                EditRefusal::NothingToUndo
                    | EditRefusal::NothingToRedo
                    | EditRefusal::StoryBoundary
            )
        {
            self.last_refusal = Some(refusal.clone());
        }
        result
    }

    fn dispatch_inner(&mut self, cmd: EditorCommand) -> Result<CommandOutcome, EditRefusal> {
        match cmd {
            EditorCommand::Undo => self.undo(),
            EditorCommand::Redo => self.redo(),
            EditorCommand::SaveNow => Ok(CommandOutcome::SaveRequested),
            EditorCommand::SetTrackChanges(author) => {
                self.doc.set_track_changes(author);
                Ok(CommandOutcome::ViewUpdated)
            }
            EditorCommand::Copy
            | EditorCommand::CopyLink
            | EditorCommand::Cut
            | EditorCommand::Paste(_)
            | EditorCommand::PasteTextOnly(_) => self.dispatch_clipboard(cmd),
            EditorCommand::InsertText(_)
            | EditorCommand::ReplaceRange { .. }
            | EditorCommand::DeleteBackward
            | EditorCommand::DeleteForward
            | EditorCommand::DeleteWordBackward
            | EditorCommand::DeleteWordForward
            | EditorCommand::DeleteSelection
            | EditorCommand::SplitParagraph
            | EditorCommand::InsertLineBreak
            | EditorCommand::InsertPageBreak
            | EditorCommand::InsertTable { .. }
            | EditorCommand::InsertTab
            | EditorCommand::OutdentTab
            | EditorCommand::SelectAll
            | EditorCommand::SetSelection(_)
            | EditorCommand::ImePreedit { .. }
            | EditorCommand::ImeCommit(_)
            | EditorCommand::ImeCancel => self.dispatch_edit(cmd),
            EditorCommand::ToggleBold
            | EditorCommand::ToggleItalic
            | EditorCommand::ToggleUnderline
            | EditorCommand::ToggleStrikethrough
            | EditorCommand::ToggleSuperscript
            | EditorCommand::ToggleSubscript
            | EditorCommand::SetFontFamily(_)
            | EditorCommand::SetFontSize(_)
            | EditorCommand::GrowFont
            | EditorCommand::ShrinkFont
            | EditorCommand::GrowFontOnePoint
            | EditorCommand::ShrinkFontOnePoint
            | EditorCommand::SetTextColor(_)
            | EditorCommand::SetHighlight(_)
            | EditorCommand::ResetCharacterFormatting
            | EditorCommand::ResetParagraphFormatting
            | EditorCommand::ClearFormatting => self.dispatch_format(cmd),
            EditorCommand::ApplyStyle(_)
            | EditorCommand::Align(_)
            | EditorCommand::IncreaseIndent
            | EditorCommand::DecreaseIndent
            | EditorCommand::SetIndents { .. }
            | EditorCommand::SetLineSpacing(_)
            | EditorCommand::SetCustomSpacing { .. }
            | EditorCommand::SetParagraphSpacing { .. }
            | EditorCommand::ToggleSpaceBefore
            | EditorCommand::ToggleSpaceAfter
            | EditorCommand::TogglePagination(_)
            | EditorCommand::ToggleBulletedList
            | EditorCommand::ToggleNumberedList
            | EditorCommand::ApplyBullets(_)
            | EditorCommand::ApplyNumbering(_)
            | EditorCommand::AddTabStop(_, _)
            | EditorCommand::MoveTabStop { .. }
            | EditorCommand::RemoveTabStop(_)
            | EditorCommand::InsertOrEditLink { .. }
            | EditorCommand::ApplyLink { .. }
            | EditorCommand::RemoveLink
            | EditorCommand::SetPageSetup(_)
            | EditorCommand::SetMargins { .. } => self.dispatch_paragraph_and_page(cmd),
            EditorCommand::SetFindQuery(_)
            | EditorCommand::FindNext
            | EditorCommand::FindPrevious
            | EditorCommand::ReplaceCurrent(_)
            | EditorCommand::ReplaceAll(_)
            | EditorCommand::CloseFind => self.dispatch_find(cmd),
            _ => Ok(self.dispatch_view(&cmd)),
        }
    }

    fn dispatch_edit(&mut self, cmd: EditorCommand) -> Result<CommandOutcome, EditRefusal> {
        match cmd {
            EditorCommand::InsertText(text) => self.handle_insert_text(&text, true),
            EditorCommand::ReplaceRange { range, text } => {
                self.selection = range;
                self.pending_format = None;
                self.handle_insert_text(&text, false)
            }
            EditorCommand::DeleteBackward => self.handle_delete_backward(),
            EditorCommand::DeleteForward => self.handle_delete_forward(),
            EditorCommand::DeleteWordBackward => self.handle_delete_word(true),
            EditorCommand::DeleteWordForward => self.handle_delete_word(false),
            EditorCommand::DeleteSelection => self.handle_delete_selection(),
            EditorCommand::SplitParagraph => self.handle_split_paragraph(),
            EditorCommand::InsertLineBreak => self.handle_insert_break(BreakKind::Line),
            EditorCommand::InsertPageBreak => self.handle_insert_break(BreakKind::Page),
            EditorCommand::InsertTable { rows, cols } => self.handle_insert_table(rows, cols),
            EditorCommand::InsertTab => self.handle_tab(false),
            EditorCommand::OutdentTab => self.handle_tab(true),
            EditorCommand::SelectAll => self.handle_select_all(),
            EditorCommand::SetSelection(range) => {
                self.doc.selection_format(range)?;
                self.selection = range;
                self.pending_format = None;
                self.ime = None;
                self.break_undo_coalescing();
                Ok(CommandOutcome::SelectionChanged)
            }
            EditorCommand::ImePreedit { text, cursor_utf8 } => {
                let replace_range = self
                    .ime
                    .as_ref()
                    .map_or(self.selection, |existing| existing.replace_range);
                self.ime = Some(ImeComposition {
                    text,
                    cursor_utf8,
                    replace_range,
                });
                Ok(CommandOutcome::ViewUpdated)
            }
            EditorCommand::ImeCommit(text) => {
                let range = self
                    .ime
                    .take()
                    .map_or(self.selection, |comp| comp.replace_range);
                self.selection = range;
                self.handle_insert_text(&text, false)
            }
            EditorCommand::ImeCancel => {
                self.ime = None;
                Ok(CommandOutcome::NoOp)
            }
            _ => Ok(CommandOutcome::NoOp),
        }
    }

    fn dispatch_clipboard(&mut self, cmd: EditorCommand) -> Result<CommandOutcome, EditRefusal> {
        match cmd {
            EditorCommand::Copy => {
                if self.selection.is_collapsed() {
                    return Ok(CommandOutcome::NoOp);
                }
                let payload = self.doc.export_clipboard(self.selection)?;
                Ok(CommandOutcome::Clipboard {
                    payload,
                    mutated: false,
                })
            }
            EditorCommand::Cut => {
                if self.selection.is_collapsed() {
                    return Ok(CommandOutcome::NoOp);
                }
                let payload = self.doc.export_clipboard(self.selection)?;
                let snap = self.begin_story_undo(self.selection, false, false);
                let caret = self.doc.delete_range(self.selection)?;
                self.commit_mutation(snap, DocRange::collapsed(caret), None);
                Ok(CommandOutcome::Clipboard {
                    payload,
                    mutated: true,
                })
            }
            EditorCommand::CopyLink => Ok(self.copy_active_link()),
            EditorCommand::Paste(payload) => self.handle_paste(&payload, false),
            EditorCommand::PasteTextOnly(payload) => self.handle_paste(&payload, true),
            _ => Ok(CommandOutcome::NoOp),
        }
    }

    fn dispatch_format(&mut self, cmd: EditorCommand) -> Result<CommandOutcome, EditRefusal> {
        match cmd {
            EditorCommand::ToggleBold => {
                let on = self.selection_format().bold != TriState::On;
                self.apply_char_toggle(|p| p.bold = Some(on))
            }
            EditorCommand::ToggleItalic => {
                let on = self.selection_format().italic != TriState::On;
                self.apply_char_toggle(|p| p.italic = Some(on))
            }
            EditorCommand::ToggleUnderline => {
                let on = self.selection_format().underline != TriState::On;
                self.apply_char_toggle(|p| p.underline = Some(on))
            }
            EditorCommand::ToggleStrikethrough => {
                let on = self.selection_format().strike != TriState::On;
                self.apply_char_toggle(|p| p.strike = Some(on))
            }
            EditorCommand::ToggleSuperscript => {
                let on = self.selection_format().superscript != TriState::On;
                let va = if on {
                    VerticalAlign::Superscript
                } else {
                    VerticalAlign::Baseline
                };
                self.apply_char_toggle(|p| p.vertical_align = Some(va))
            }
            EditorCommand::ToggleSubscript => {
                let on = self.selection_format().subscript != TriState::On;
                let va = if on {
                    VerticalAlign::Subscript
                } else {
                    VerticalAlign::Baseline
                };
                self.apply_char_toggle(|p| p.vertical_align = Some(va))
            }
            EditorCommand::SetFontFamily(family) => {
                self.apply_char_toggle(|p| p.font_family = Some(family.clone()))
            }
            EditorCommand::SetFontSize(half_pt) => {
                let clamped = half_pt.clamp(2, 3_276);
                self.apply_char_toggle(|p| p.font_size_half_pt = Some(clamped))
            }
            EditorCommand::GrowFont => self.step_font_size_ladder(true),
            EditorCommand::ShrinkFont => self.step_font_size_ladder(false),
            EditorCommand::GrowFontOnePoint => self.step_font_size_delta(2),
            EditorCommand::ShrinkFontOnePoint => self.step_font_size_delta(-2),
            EditorCommand::SetTextColor(color) => {
                let normalized = color.map(|c| c.trim_start_matches('#').to_ascii_uppercase());
                self.apply_char_toggle(|p| p.set_color_hex(normalized.clone()))
            }
            EditorCommand::SetHighlight(hl) => self.apply_char_toggle(|p| p.set_highlight(hl)),
            EditorCommand::ResetCharacterFormatting => {
                let target = self.char_format_target();
                let snap = self.begin_story_undo(target, false, false);
                self.doc.reset_char_formatting(target)?;
                self.pending_format = None;
                self.commit_mutation(snap, self.selection, None);
                Ok(CommandOutcome::DocumentChanged {
                    revision: self.revision,
                })
            }
            EditorCommand::ResetParagraphFormatting => {
                let snap = self.begin_story_undo(self.selection, false, false);
                self.doc.reset_para_formatting(self.selection)?;
                self.commit_mutation(snap, self.selection, None);
                Ok(CommandOutcome::DocumentChanged {
                    revision: self.revision,
                })
            }
            EditorCommand::ClearFormatting => {
                let target = self.char_format_target();
                let snap = self.begin_story_undo(self.selection, false, false);
                self.doc.reset_char_formatting(target)?;
                self.doc.reset_para_formatting(self.selection)?;
                self.pending_format = None;
                self.commit_mutation(snap, self.selection, None);
                Ok(CommandOutcome::DocumentChanged {
                    revision: self.revision,
                })
            }
            _ => Ok(CommandOutcome::NoOp),
        }
    }

    fn dispatch_paragraph_and_page(
        &mut self,
        cmd: EditorCommand,
    ) -> Result<CommandOutcome, EditRefusal> {
        let is_page = matches!(
            cmd,
            EditorCommand::SetPageSetup(_) | EditorCommand::SetMargins { .. }
        );
        let snap = if is_page {
            self.begin_page_setup_undo()
        } else {
            self.begin_story_undo(self.selection, false, false)
        };
        let next_sel = match cmd {
            EditorCommand::SetPageSetup(setup) => {
                self.doc.set_page_setup(setup)?;
                self.selection
            }
            EditorCommand::SetMargins {
                top_twips,
                bottom_twips,
                left_twips,
                right_twips,
            } => {
                self.apply_margins(top_twips, bottom_twips, left_twips, right_twips)?;
                self.selection
            }
            EditorCommand::InsertOrEditLink { url, text, tooltip }
            | EditorCommand::ApplyLink { url, text, tooltip } => {
                match self.apply_insert_or_edit_link(&url, text.as_deref(), tooltip.as_deref()) {
                    Ok(sel) => sel,
                    Err(err) => {
                        self.rollback_draft(snap);
                        return Err(err);
                    }
                }
            }
            EditorCommand::RemoveLink => {
                self.doc.remove_hyperlink(self.selection)?;
                self.selection
            }
            other => {
                self.apply_paragraph_cmd(other)?;
                self.selection
            }
        };
        self.commit_mutation(snap, next_sel, None);
        Ok(CommandOutcome::DocumentChanged {
            revision: self.revision,
        })
    }

    fn apply_margins(
        &mut self,
        top_twips: Option<i32>,
        bottom_twips: Option<i32>,
        left_twips: Option<i32>,
        right_twips: Option<i32>,
    ) -> Result<(), EditRefusal> {
        let mut setup = self.doc.page_setup().clone();
        if let Some(v) = top_twips {
            setup.margin_top_twips = v;
        }
        if let Some(v) = bottom_twips {
            setup.margin_bottom_twips = v;
        }
        if let Some(v) = left_twips {
            setup.margin_left_twips = v;
        }
        if let Some(v) = right_twips {
            setup.margin_right_twips = v;
        }
        self.doc.set_page_setup(setup)
    }

    fn apply_paragraph_cmd(&mut self, cmd: EditorCommand) -> Result<(), EditRefusal> {
        match cmd {
            EditorCommand::ApplyStyle(style) => self.doc.apply_style(self.selection, style),
            EditorCommand::Align(align) => self
                .doc
                .apply_paragraph_format(self.selection, |p| p.alignment = Some(align)),
            EditorCommand::IncreaseIndent => self.doc.indent_delta(self.selection, 720),
            EditorCommand::DecreaseIndent => self.doc.indent_delta(self.selection, -720),
            EditorCommand::SetIndents {
                left_twips,
                right_twips,
                first_line_twips,
            } => self
                .doc
                .set_indents(self.selection, left_twips, right_twips, first_line_twips),
            EditorCommand::SetLineSpacing(preset) => {
                self.doc.apply_paragraph_format(self.selection, |p| {
                    p.line_spacing = Some(preset.to_spacing());
                })
            }
            EditorCommand::SetCustomSpacing {
                line_spacing,
                space_before_twips,
                space_after_twips,
            }
            | EditorCommand::SetParagraphSpacing {
                line_spacing,
                space_before_twips,
                space_after_twips,
            } => self.apply_custom_spacing(line_spacing, space_before_twips, space_after_twips),
            EditorCommand::ToggleSpaceBefore => {
                let val = if self.selection_format().has_space_before {
                    0
                } else {
                    240
                };
                self.doc
                    .apply_paragraph_format(self.selection, |p| p.space_before_twips = Some(val))
            }
            EditorCommand::ToggleSpaceAfter => {
                let val = if self.selection_format().has_space_after {
                    0
                } else {
                    160
                };
                self.doc
                    .apply_paragraph_format(self.selection, |p| p.space_after_twips = Some(val))
            }
            EditorCommand::TogglePagination(flag) => self.toggle_pagination(flag),
            other => self.apply_list_or_tab_cmd(&other),
        }
    }

    fn apply_custom_spacing(
        &mut self,
        line_spacing: Option<f_office::editable::LineSpacing>,
        space_before_twips: Option<u32>,
        space_after_twips: Option<u32>,
    ) -> Result<(), EditRefusal> {
        self.doc.apply_paragraph_format(self.selection, |p| {
            if let Some(ls) = line_spacing {
                p.line_spacing = Some(ls);
            }
            if let Some(before) = space_before_twips {
                p.space_before_twips = Some(before);
            }
            if let Some(after) = space_after_twips {
                p.space_after_twips = Some(after);
            }
        })
    }

    fn apply_list_or_tab_cmd(&mut self, cmd: &EditorCommand) -> Result<(), EditRefusal> {
        match *cmd {
            EditorCommand::ToggleBulletedList => {
                let choice = if self.selection_format().list_kind == Some(ListKind::Bulleted) {
                    BulletChoice::None
                } else {
                    BulletChoice::Disc
                };
                self.doc.apply_bullets(self.selection, choice)
            }
            EditorCommand::ToggleNumberedList => {
                let choice = if self.selection_format().list_kind == Some(ListKind::Numbered) {
                    NumberingChoice::None
                } else {
                    NumberingChoice::Decimal
                };
                self.doc.apply_numbering(self.selection, choice)
            }
            EditorCommand::ApplyBullets(choice) => self.doc.apply_bullets(self.selection, choice),
            EditorCommand::ApplyNumbering(choice) => {
                self.doc.apply_numbering(self.selection, choice)
            }
            EditorCommand::AddTabStop(kind, pos) => self.doc.add_tab_stop(
                self.selection,
                TabStop {
                    kind,
                    position_twips: pos,
                },
            ),
            EditorCommand::MoveTabStop {
                from_twips,
                to_twips,
            } => self.doc.move_tab_stop(self.selection, from_twips, to_twips),
            EditorCommand::RemoveTabStop(pos) => self.doc.remove_tab_stop(self.selection, pos),
            _ => Ok(()),
        }
    }

    fn dispatch_find(&mut self, cmd: EditorCommand) -> Result<CommandOutcome, EditRefusal> {
        match cmd {
            EditorCommand::SetFindQuery(query) => {
                self.find_query = Some(query);
                self.refresh_find_matches();
                if let Some(first) = self.find_matches.first() {
                    self.current_match = Some(0);
                    self.selection = first.range;
                } else {
                    self.current_match = None;
                }
                Ok(CommandOutcome::SelectionChanged)
            }
            EditorCommand::FindNext => Ok(self.step_find_match(true)),
            EditorCommand::FindPrevious => Ok(self.step_find_match(false)),
            EditorCommand::ReplaceCurrent(replacement) => self.handle_replace_current(&replacement),
            EditorCommand::ReplaceAll(replacement) => self.handle_replace_all(&replacement),
            EditorCommand::CloseFind => {
                self.find_query = None;
                self.find_matches.clear();
                self.current_match = None;
                if matches!(
                    self.view_state.active_dialog,
                    Some(UiDialog::Find | UiDialog::FindAndReplace)
                ) {
                    self.view_state.active_dialog = None;
                }
                Ok(CommandOutcome::ViewUpdated)
            }
            _ => Ok(CommandOutcome::NoOp),
        }
    }

    fn dispatch_view(&mut self, cmd: &EditorCommand) -> CommandOutcome {
        match *cmd {
            EditorCommand::ToggleRuler => self.view_state.show_ruler = !self.view_state.show_ruler,
            EditorCommand::ToggleFormattingMarks => {
                self.view_state.show_formatting_marks = !self.view_state.show_formatting_marks;
            }
            EditorCommand::ToggleCompactChrome => {
                self.view_state.compact_chrome = !self.view_state.compact_chrome;
            }
            EditorCommand::ToggleWordCountPill => {
                self.view_state.show_word_count_pill = !self.view_state.show_word_count_pill;
            }
            EditorCommand::SetZoom(zoom) => self.view_state.zoom = zoom,
            EditorCommand::SetTheme(theme) => self.view_state.theme = theme,
            EditorCommand::SetMeasurementUnit(unit) => self.view_state.unit = unit,
            EditorCommand::FocusTitle => self.view_state.active_dialog = Some(UiDialog::FocusTitle),
            EditorCommand::OpenPageSetup => {
                self.view_state.active_dialog = Some(UiDialog::PageSetup);
            }
            EditorCommand::OpenFind => self.view_state.active_dialog = Some(UiDialog::Find),
            EditorCommand::OpenReplace => {
                self.view_state.active_dialog = Some(UiDialog::FindAndReplace);
            }
            EditorCommand::OpenLinkPopover => {
                self.view_state.active_dialog = Some(UiDialog::LinkPopover);
            }
            EditorCommand::OpenInsertTable => {
                self.view_state.active_dialog = Some(UiDialog::InsertTable);
            }
            EditorCommand::OpenIndentation => {
                self.view_state.active_dialog = Some(UiDialog::Indentation);
            }
            EditorCommand::OpenSpacing => {
                self.view_state.active_dialog = Some(UiDialog::CustomSpacing);
            }
            EditorCommand::OpenWordCount => {
                self.view_state.active_dialog = Some(UiDialog::WordCount);
            }
            EditorCommand::OpenMenuSearch => {
                self.view_state.active_dialog = Some(UiDialog::MenuSearch);
            }
            EditorCommand::OpenShortcuts => {
                self.view_state.active_dialog = Some(UiDialog::KeyboardShortcuts);
            }
            EditorCommand::CloseDialog => self.view_state.active_dialog = None,
            _ => return CommandOutcome::NoOp,
        }
        CommandOutcome::ViewUpdated
    }

    fn handle_insert_text(
        &mut self,
        text: &str,
        allow_coalesce: bool,
    ) -> Result<CommandOutcome, EditRefusal> {
        if text.is_empty() && self.selection.is_collapsed() {
            return Ok(CommandOutcome::NoOp);
        }
        let was_collapsed = self.selection.is_collapsed();
        let can_merge = allow_coalesce
            && was_collapsed
            && !text.contains('\n')
            && self
                .undo_stack
                .back()
                .and_then(|e| e.coalesce)
                .is_some_and(|prev| {
                    prev.story == self.selection.focus.story
                        && prev.node_id == self.selection.focus.node_id
                        && prev.end_offset == self.selection.focus.offset
                });
        let snap = (!can_merge).then(|| self.begin_story_undo(self.selection, false, false));
        let override_props = self.effective_insert_props();
        let caret = if was_collapsed {
            self.selection.focus
        } else {
            self.doc.delete_range(self.selection)?
        };
        let end_pos = self.doc.insert_text(caret, text, override_props.as_ref())?;
        self.pending_format = None;

        let coalesce =
            (allow_coalesce && was_collapsed && !text.contains('\n')).then_some(TypingCoalesce {
                story: end_pos.story,
                node_id: end_pos.node_id,
                end_offset: end_pos.offset,
            });
        if can_merge {
            if let Some(last) = self.undo_stack.back_mut() {
                last.coalesce = coalesce;
            }
            self.selection = DocRange::collapsed(end_pos);
            self.redo_stack.clear();
            self.revision += 1;
        } else if let Some(snap) = snap {
            self.commit_mutation(snap, DocRange::collapsed(end_pos), coalesce);
        }
        Ok(CommandOutcome::DocumentChanged {
            revision: self.revision,
        })
    }

    fn handle_delete_backward(&mut self) -> Result<CommandOutcome, EditRefusal> {
        if !self.selection.is_collapsed() {
            let snap = self.begin_story_undo(self.selection, false, false);
            let caret = self.doc.delete_range(self.selection)?;
            self.commit_mutation(snap, DocRange::collapsed(caret), None);
            return Ok(CommandOutcome::DocumentChanged {
                revision: self.revision,
            });
        }
        let pos = self.selection.focus;
        if pos.offset == 0
            && let Some(outcome) = self.handle_backspace_at_para_start(pos)?
        {
            return Ok(outcome);
        }
        let snap = self.begin_story_undo(self.selection, pos.offset == 0, false);
        match self.doc.delete_backward(pos) {
            Ok(caret) => {
                self.commit_mutation(snap, DocRange::collapsed(caret), None);
                Ok(CommandOutcome::DocumentChanged {
                    revision: self.revision,
                })
            }
            Err(EditRefusal::StoryBoundary) => Ok(CommandOutcome::NoOp),
            Err(err) => Err(err),
        }
    }

    fn handle_backspace_at_para_start(
        &mut self,
        pos: DocPosition,
    ) -> Result<Option<CommandOutcome>, EditRefusal> {
        let Some(para) = self.doc.paragraph(pos.story, pos.node_id) else {
            return Ok(None);
        };
        if para.props.num_id.is_some() {
            // Word rules E05/E06: first Backspace removes only the bullet/number marker while
            // keeping the list text's left indent; a second Backspace clears the indent.
            let snap = self.begin_story_undo(DocRange::collapsed(pos), false, false);
            let level = i32::from(para.props.num_level.unwrap_or(0));
            let kept_indent = para
                .props
                .indent_left_twips
                .unwrap_or_else(|| (level + 1) * 720);
            self.doc.apply_list(DocRange::collapsed(pos), None, 0)?;
            self.doc
                .apply_paragraph_format(DocRange::collapsed(pos), |p| {
                    p.indent_left_twips = Some(kept_indent);
                    p.indent_first_line_twips = None;
                })?;
            self.commit_mutation(snap, DocRange::collapsed(pos), None);
            return Ok(Some(CommandOutcome::DocumentChanged {
                revision: self.revision,
            }));
        }
        if para.props.indent_first_line_twips.unwrap_or(0) > 0 {
            let snap = self.begin_story_undo(DocRange::collapsed(pos), false, false);
            self.doc
                .apply_paragraph_format(DocRange::collapsed(pos), |p| {
                    p.indent_first_line_twips = None;
                })?;
            self.commit_mutation(snap, DocRange::collapsed(pos), None);
            return Ok(Some(CommandOutcome::DocumentChanged {
                revision: self.revision,
            }));
        }
        if para.props.indent_left_twips.unwrap_or(0) > 0 {
            let snap = self.begin_story_undo(DocRange::collapsed(pos), false, false);
            self.doc
                .apply_paragraph_format(DocRange::collapsed(pos), |p| {
                    p.indent_left_twips = None;
                })?;
            self.commit_mutation(snap, DocRange::collapsed(pos), None);
            return Ok(Some(CommandOutcome::DocumentChanged {
                revision: self.revision,
            }));
        }
        Ok(None)
    }

    fn handle_delete_forward(&mut self) -> Result<CommandOutcome, EditRefusal> {
        if !self.selection.is_collapsed() {
            let snap = self.begin_story_undo(self.selection, false, false);
            let caret = self.doc.delete_range(self.selection)?;
            self.commit_mutation(snap, DocRange::collapsed(caret), None);
            return Ok(CommandOutcome::DocumentChanged {
                revision: self.revision,
            });
        }
        let snap = self.begin_story_undo(self.selection, false, true);
        match self.doc.delete_forward(self.selection.focus) {
            Ok(caret) => {
                self.commit_mutation(snap, DocRange::collapsed(caret), None);
                Ok(CommandOutcome::DocumentChanged {
                    revision: self.revision,
                })
            }
            Err(EditRefusal::StoryBoundary) => Ok(CommandOutcome::NoOp),
            Err(err) => Err(err),
        }
    }

    fn handle_delete_word(&mut self, backward: bool) -> Result<CommandOutcome, EditRefusal> {
        if !self.selection.is_collapsed() {
            return self.handle_delete_selection();
        }
        let pos = self.selection.focus;
        let Some(para) = self.doc.paragraph(pos.story, pos.node_id) else {
            return if backward {
                self.handle_delete_backward()
            } else {
                self.handle_delete_forward()
            };
        };
        let text = para.plain_text();
        if !text.is_char_boundary(pos.offset) {
            return if backward {
                self.handle_delete_backward()
            } else {
                self.handle_delete_forward()
            };
        }
        let target_offset = if backward {
            prev_word_boundary(&text, pos.offset)
        } else {
            next_word_boundary(&text, pos.offset)
        };
        if target_offset == pos.offset {
            return if backward {
                self.handle_delete_backward()
            } else {
                self.handle_delete_forward()
            };
        }
        let range = if backward {
            DocRange::new(DocPosition::new(pos.story, pos.node_id, target_offset), pos)
        } else {
            DocRange::new(pos, DocPosition::new(pos.story, pos.node_id, target_offset))
        };
        let snap = self.begin_story_undo(range, false, false);
        let caret = self.doc.delete_range(range)?;
        self.commit_mutation(snap, DocRange::collapsed(caret), None);
        Ok(CommandOutcome::DocumentChanged {
            revision: self.revision,
        })
    }

    fn handle_delete_selection(&mut self) -> Result<CommandOutcome, EditRefusal> {
        if self.selection.is_collapsed() {
            return Ok(CommandOutcome::NoOp);
        }
        let snap = self.begin_story_undo(self.selection, false, false);
        let caret = self.doc.delete_range(self.selection)?;
        self.commit_mutation(snap, DocRange::collapsed(caret), None);
        Ok(CommandOutcome::DocumentChanged {
            revision: self.revision,
        })
    }

    fn handle_split_paragraph(&mut self) -> Result<CommandOutcome, EditRefusal> {
        let snap = self.begin_story_undo(self.selection, false, false);
        let carried_format = self.effective_insert_props();
        let caret = if self.selection.is_collapsed() {
            self.selection.focus
        } else {
            self.doc.delete_range(self.selection)?
        };
        let next = self.doc.split_paragraph(caret)?;
        self.pending_format = carried_format;
        self.commit_mutation(snap, DocRange::collapsed(next), None);
        Ok(CommandOutcome::DocumentChanged {
            revision: self.revision,
        })
    }

    fn handle_insert_break(&mut self, kind: BreakKind) -> Result<CommandOutcome, EditRefusal> {
        let snap = self.begin_story_undo(self.selection, false, false);
        let caret = if self.selection.is_collapsed() {
            self.selection.focus
        } else {
            self.doc.delete_range(self.selection)?
        };
        let next = self.doc.insert_break(caret, kind)?;
        self.commit_mutation(snap, DocRange::collapsed(next), None);
        Ok(CommandOutcome::DocumentChanged {
            revision: self.revision,
        })
    }

    fn handle_insert_table(
        &mut self,
        rows: usize,
        cols: usize,
    ) -> Result<CommandOutcome, EditRefusal> {
        let snap = self.begin_story_undo(self.selection, false, false);
        let insert_at = if self.selection.is_collapsed() {
            self.selection.focus
        } else {
            match self.doc.delete_range(self.selection) {
                Ok(pos) => pos,
                Err(err) => {
                    self.rollback_draft(snap);
                    return Err(err);
                }
            }
        };
        let cell_start = match self.doc.insert_table(insert_at, rows, cols) {
            Ok(pos) => pos,
            Err(err) => {
                self.rollback_draft(snap);
                return Err(err);
            }
        };
        self.pending_format = None;
        self.ime = None;
        self.commit_mutation(snap, DocRange::collapsed(cell_start), None);
        Ok(CommandOutcome::DocumentChanged {
            revision: self.revision,
        })
    }

    fn handle_tab(&mut self, shift: bool) -> Result<CommandOutcome, EditRefusal> {
        let pos = self.selection.focus;
        let at_start_list = self.selection.is_collapsed()
            && pos.offset == 0
            && self
                .doc
                .paragraph(pos.story, pos.node_id)
                .is_some_and(|p| p.props.num_id.is_some());
        if at_start_list {
            let delta = if shift { -720 } else { 720 };
            let snap = self.begin_story_undo(self.selection, false, false);
            self.doc.indent_delta(self.selection, delta)?;
            self.commit_mutation(snap, self.selection, None);
            return Ok(CommandOutcome::DocumentChanged {
                revision: self.revision,
            });
        }
        if shift {
            return Ok(CommandOutcome::NoOp);
        }
        let at_start_nonempty = self.selection.is_collapsed()
            && pos.offset == 0
            && self
                .doc
                .paragraph(pos.story, pos.node_id)
                .is_some_and(|p| p.text_len() > 0);
        if at_start_nonempty {
            let snap = self.begin_story_undo(self.selection, false, false);
            self.doc.apply_paragraph_format(self.selection, |p| {
                let cur = p.indent_first_line_twips.unwrap_or(0);
                p.indent_first_line_twips = Some(cur + 720);
            })?;
            self.commit_mutation(snap, self.selection, None);
            return Ok(CommandOutcome::DocumentChanged {
                revision: self.revision,
            });
        }
        self.handle_insert_break(BreakKind::Tab)
    }

    fn handle_select_all(&mut self) -> Result<CommandOutcome, EditRefusal> {
        let story = self.selection.focus.story;
        let range = self
            .doc
            .story_range(story)
            .ok_or(EditRefusal::InvalidPosition)?;
        self.selection = range;
        self.pending_format = None;
        self.break_undo_coalescing();
        Ok(CommandOutcome::SelectionChanged)
    }

    fn handle_paste(
        &mut self,
        payload: &ClipboardPayload,
        plain_only: bool,
    ) -> Result<CommandOutcome, EditRefusal> {
        let snap = self.begin_story_undo(self.selection, false, false);
        let is_plain_paste =
            plain_only || (payload.ooxml_fragment.is_none() && payload.html.is_none());
        let caret = if is_plain_paste && let Some(props) = self.pending_format.clone() {
            self.paste_plain_with_props(&payload.plain_text, &props)?
        } else {
            self.doc
                .import_clipboard(self.selection, payload, plain_only)?
        };
        self.pending_format = None;
        self.commit_mutation(snap, DocRange::collapsed(caret), None);
        Ok(CommandOutcome::DocumentChanged {
            revision: self.revision,
        })
    }

    fn paste_plain_with_props(
        &mut self,
        text: &str,
        props: &RunProps,
    ) -> Result<DocPosition, EditRefusal> {
        let mut caret = self.doc.delete_range(self.selection)?;
        let normalized = text.replace("\r\n", "\n");
        let mut first = true;
        for line in normalized.split('\n') {
            if !first {
                caret = self.doc.split_paragraph(caret)?;
            }
            first = false;
            if !line.is_empty() {
                caret = self.doc.insert_text(caret, line, Some(props))?;
            }
        }
        Ok(caret)
    }

    fn apply_char_toggle(
        &mut self,
        mutate: impl Fn(&mut RunProps),
    ) -> Result<CommandOutcome, EditRefusal> {
        let target = self.char_format_target();
        if target.is_collapsed() {
            let mut props = self.pending_format.clone().unwrap_or_default();
            mutate(&mut props);
            self.pending_format = Some(props);
            return Ok(CommandOutcome::ViewUpdated);
        }
        let snap = self.begin_story_undo(target, false, false);
        self.doc.apply_run_format(target, mutate)?;
        self.commit_mutation(snap, self.selection, None);
        Ok(CommandOutcome::DocumentChanged {
            revision: self.revision,
        })
    }

    fn step_font_size_ladder(&mut self, grow: bool) -> Result<CommandOutcome, EditRefusal> {
        let cur = self
            .selection_format()
            .font_size_half_pt
            .unwrap_or(DEFAULT_FONT_SIZE_HALF_PT);
        let next = if grow {
            WORD_FONT_SIZES_HALF_PT
                .iter()
                .copied()
                .find(|&s| s > cur)
                .unwrap_or_else(|| cur.saturating_add(20).min(3_276))
        } else {
            WORD_FONT_SIZES_HALF_PT
                .iter()
                .rev()
                .copied()
                .find(|&s| s < cur)
                .unwrap_or_else(|| cur.saturating_sub(2).max(2))
        };
        self.apply_char_toggle(|p| p.font_size_half_pt = Some(next))
    }

    fn step_font_size_delta(&mut self, delta_half_pt: i32) -> Result<CommandOutcome, EditRefusal> {
        let cur = self
            .selection_format()
            .font_size_half_pt
            .unwrap_or(DEFAULT_FONT_SIZE_HALF_PT);
        let next = cur.saturating_add_signed(delta_half_pt).clamp(2, 3_276);
        self.apply_char_toggle(|p| p.font_size_half_pt = Some(next))
    }

    /// Word rule (E40/E41): if caret is collapsed strictly inside a word, format that whole word;
    /// at a word boundary, keep collapsed so pending format applies to next typed characters.
    fn char_format_target(&self) -> DocRange {
        if !self.selection.is_collapsed() {
            return self.selection;
        }
        let pos = self.selection.focus;
        let Some(para) = self.doc.paragraph(pos.story, pos.node_id) else {
            return self.selection;
        };
        let text = para.plain_text();
        let left_word = text
            .get(..pos.offset)
            .and_then(|s| s.chars().next_back())
            .is_some_and(char::is_alphanumeric);
        let right_word = text
            .get(pos.offset..)
            .and_then(|s| s.chars().next())
            .is_some_and(char::is_alphanumeric);
        if left_word && right_word {
            let start = word_start_at(&text, pos.offset);
            let end = word_end_at(&text, pos.offset);
            return DocRange::new(
                DocPosition::new(pos.story, pos.node_id, start),
                DocPosition::new(pos.story, pos.node_id, end),
            );
        }
        self.selection
    }

    fn effective_insert_props(&self) -> Option<RunProps> {
        if self.pending_format.is_some() {
            return self.pending_format.clone();
        }
        if !self.selection.is_collapsed() {
            // E39: typing over a selection takes the direct run formatting of the first selected
            // character (without stamping inherited style font/size defaults as direct overrides).
            let pos = self
                .first_selected_char_range()
                .map_or(self.selection.anchor, |r| r.anchor);
            let para = self.doc.paragraph(pos.story, pos.node_id)?;
            let mut props = para.direct_run_props_at(pos.offset);
            props.rpr_change = None;
            return Some(props);
        }
        None
    }

    /// Returns a single-character [`DocRange`] covering the first selected character of
    /// `self.selection` (handling both forward and backward selections and selections starting at
    /// the end of a paragraph).
    fn first_selected_char_range(&self) -> Option<DocRange> {
        let story = self.selection.anchor.story;
        let a_idx = self
            .doc
            .story_paragraph_index(story, self.selection.anchor.node_id)?;
        let f_idx = self
            .doc
            .story_paragraph_index(story, self.selection.focus.node_id)?;
        let (start_idx, start_off, end_idx, end_off) =
            if (a_idx, self.selection.anchor.offset) <= (f_idx, self.selection.focus.offset) {
                (
                    a_idx,
                    self.selection.anchor.offset,
                    f_idx,
                    self.selection.focus.offset,
                )
            } else {
                (
                    f_idx,
                    self.selection.focus.offset,
                    a_idx,
                    self.selection.anchor.offset,
                )
            };
        for idx in start_idx..=end_idx {
            let Some(para) = self.doc.paragraph_at_story_index(story, idx) else {
                continue;
            };
            let from = if idx == start_idx { start_off } else { 0 };
            let text = para.plain_text();
            let to = if idx == end_idx { end_off } else { text.len() };
            if from < to
                && let Some(ch) = text.get(from..to).and_then(|s| s.chars().next())
            {
                let start_pos = DocPosition::new(story, para.id, from);
                let end_pos = DocPosition::new(story, para.id, from + ch.len_utf8());
                return Some(DocRange::new(start_pos, end_pos));
            }
        }
        None
    }

    fn toggle_pagination(&mut self, flag: PaginationFlag) -> Result<(), EditRefusal> {
        let fmt = self.selection_format();
        self.doc.apply_paragraph_format(self.selection, |p| {
            apply_pagination_flag(p, flag, &fmt);
        })
    }

    fn copy_active_link(&self) -> CommandOutcome {
        let Some(url) = self.selection_format().active_link_url else {
            return CommandOutcome::NoOp;
        };
        CommandOutcome::Clipboard {
            payload: ClipboardPayload {
                ooxml_fragment: None,
                html: None,
                plain_text: url,
            },
            mutated: false,
        }
    }

    fn apply_insert_or_edit_link(
        &mut self,
        url: &str,
        text: Option<&str>,
        tooltip: Option<&str>,
    ) -> Result<DocRange, EditRefusal> {
        let mut target = self.selection;
        if let Some(display) = text
            && !display.is_empty()
        {
            let start = self.doc.delete_range(target)?;
            let end = self.doc.insert_text(start, display, None)?;
            target = DocRange::new(start, end);
        }
        self.doc.set_hyperlink(target, url, tooltip)
    }

    fn refresh_find_matches(&mut self) {
        self.find_matches.clear();
        let Some(query) = &self.find_query else {
            return;
        };
        let story_ids: Vec<StoryId> = self.doc.stories().keys().copied().collect();
        for story in story_ids {
            self.find_matches.extend(self.doc.find_all(story, query));
        }
    }

    fn step_find_match(&mut self, forward: bool) -> CommandOutcome {
        let count = self.find_matches.len();
        if count == 0 {
            self.current_match = None;
            return CommandOutcome::NoOp;
        }
        let next = match (self.current_match, forward) {
            (Some(i), true) => (i + 1) % count,
            (Some(i), false) => (i + count - 1) % count,
            (None, true) => 0,
            (None, false) => count - 1,
        };
        self.current_match = Some(next);
        if let Some(m) = self.find_matches.get(next) {
            self.selection = m.range;
        }
        CommandOutcome::SelectionChanged
    }

    fn handle_replace_current(&mut self, replacement: &str) -> Result<CommandOutcome, EditRefusal> {
        let Some(idx) = self.current_match else {
            return Ok(CommandOutcome::NoOp);
        };
        let Some(target) = self.find_matches.get(idx).map(|m| m.range) else {
            return Ok(CommandOutcome::NoOp);
        };
        let snap = self.begin_story_undo(target, false, false);
        let start = self.doc.delete_range(target)?;
        let end = self.doc.insert_text(start, replacement, None)?;
        self.commit_mutation(snap, DocRange::collapsed(end), None);
        self.refresh_find_matches();
        if self.find_matches.is_empty() {
            self.current_match = None;
        } else {
            let next_idx = idx % self.find_matches.len();
            self.current_match = Some(next_idx);
            if let Some(m) = self.find_matches.get(next_idx) {
                self.selection = m.range;
            }
        }
        Ok(CommandOutcome::DocumentChanged {
            revision: self.revision,
        })
    }

    fn handle_replace_all(&mut self, replacement: &str) -> Result<CommandOutcome, EditRefusal> {
        self.refresh_find_matches();
        if self.find_matches.is_empty() {
            return Ok(CommandOutcome::Replaced { count: 0 });
        }
        let snap = self.begin_full_undo();
        let matches: Vec<FindMatch> = self.find_matches.clone();
        let mut count = 0usize;
        // Replace in reverse document order so earlier offsets remain valid.
        for m in matches.into_iter().rev() {
            let start = match self.doc.delete_range(m.range) {
                Ok(pos) => pos,
                Err(err) => {
                    self.rollback_draft(snap);
                    return Err(err);
                }
            };
            if let Err(err) = self.doc.insert_text(start, replacement, None) {
                self.rollback_draft(snap);
                return Err(err);
            }
            count += 1;
        }
        let caret = self
            .doc
            .start_position(StoryId::Body)
            .unwrap_or(self.selection.focus);
        self.commit_mutation(snap, DocRange::collapsed(caret), None);
        self.refresh_find_matches();
        self.current_match = None;
        Ok(CommandOutcome::Replaced { count })
    }

    fn undo(&mut self) -> Result<CommandOutcome, EditRefusal> {
        let entry = self
            .undo_stack
            .pop_back()
            .ok_or(EditRefusal::NothingToUndo)?;
        let redo_patch = self.doc.apply_undo_patch(entry.patch);
        self.redo_stack.push(HistoryEntry {
            patch: redo_patch,
            selection: self.selection,
            coalesce: None,
        });
        self.selection = entry.selection;
        self.pending_format = None;
        self.ime = None;
        self.revision += 1;
        Ok(CommandOutcome::DocumentChanged {
            revision: self.revision,
        })
    }

    fn redo(&mut self) -> Result<CommandOutcome, EditRefusal> {
        let entry = self.redo_stack.pop().ok_or(EditRefusal::NothingToRedo)?;
        let undo_patch = self.doc.apply_undo_patch(entry.patch);
        self.undo_stack.push_back(HistoryEntry {
            patch: undo_patch,
            selection: self.selection,
            coalesce: None,
        });
        self.selection = entry.selection;
        self.pending_format = None;
        self.ime = None;
        self.revision += 1;
        Ok(CommandOutcome::DocumentChanged {
            revision: self.revision,
        })
    }

    fn begin_story_undo(&self, range: DocRange, expand_prev: bool, expand_next: bool) -> UndoDraft {
        UndoDraft {
            doc_draft: self.doc.begin_story_undo(range, expand_prev, expand_next),
            selection: self.selection,
        }
    }

    fn begin_page_setup_undo(&self) -> UndoDraft {
        UndoDraft {
            doc_draft: self.doc.begin_page_setup_undo(),
            selection: self.selection,
        }
    }

    fn begin_full_undo(&self) -> UndoDraft {
        UndoDraft {
            doc_draft: self.doc.begin_full_undo(),
            selection: self.selection,
        }
    }

    fn rollback_draft(&mut self, draft: UndoDraft) {
        let patch = self.doc.finish_undo(draft.doc_draft);
        let _ = self.doc.apply_undo_patch(patch);
    }

    fn commit_mutation(
        &mut self,
        before: UndoDraft,
        next_selection: DocRange,
        coalesce: Option<TypingCoalesce>,
    ) {
        let patch = self.doc.finish_undo(before.doc_draft);
        if self.undo_stack.len() >= MAX_UNDO_STEPS {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(HistoryEntry {
            patch,
            selection: before.selection,
            coalesce,
        });
        self.redo_stack.clear();
        self.selection = next_selection;
        self.revision += 1;
    }
}

fn apply_pagination_flag(props: &mut ParagraphProps, flag: PaginationFlag, fmt: &SelectionFormat) {
    match flag {
        PaginationFlag::KeepWithNext => props.keep_with_next = !fmt.keep_with_next,
        PaginationFlag::KeepLinesTogether => props.keep_lines_together = !fmt.keep_lines_together,
        PaginationFlag::WidowOrphanControl => props.widow_control = Some(!fmt.widow_control),
        PaginationFlag::PageBreakBefore => props.page_break_before = !fmt.page_break_before,
    }
}

fn overlay_tri(slot: &mut TriState, value: Option<bool>) {
    if let Some(on) = value {
        *slot = if on { TriState::On } else { TriState::Off };
    }
}

fn overlay_pending_format(fmt: &mut SelectionFormat, pending: &RunProps) {
    overlay_tri(&mut fmt.bold, pending.bold);
    overlay_tri(&mut fmt.italic, pending.italic);
    overlay_tri(&mut fmt.underline, pending.underline);
    overlay_tri(&mut fmt.strike, pending.strike);
    if let Some(va) = pending.vertical_align {
        overlay_tri(&mut fmt.superscript, Some(va == VerticalAlign::Superscript));
        overlay_tri(&mut fmt.subscript, Some(va == VerticalAlign::Subscript));
    }
    overlay_pending_font_and_color(fmt, pending);
}

fn overlay_pending_font_and_color(fmt: &mut SelectionFormat, pending: &RunProps) {
    if let Some(ref f) = pending.font_family {
        fmt.font_family = Some(f.clone());
    }
    if let Some(sz) = pending.font_size_half_pt {
        fmt.font_size_half_pt = Some(sz);
    }
    if let Some(ref c) = pending.color_hex {
        fmt.text_color_hex = Some(c.clone());
    }
    if pending.highlight.is_some() {
        fmt.highlight = pending.highlight;
    }
}

fn prev_word_boundary(text: &str, offset: usize) -> usize {
    let Some(prefix) = text.get(..offset) else {
        return offset;
    };
    let mut idx = prefix.len();
    for (byte, ch) in prefix.char_indices().rev() {
        if !ch.is_whitespace() {
            idx = byte + ch.len_utf8();
            break;
        }
        idx = byte;
    }
    let Some(trimmed) = text.get(..idx) else {
        return idx;
    };
    let mut start = idx;
    for (byte, ch) in trimmed.char_indices().rev() {
        if ch.is_whitespace() {
            break;
        }
        start = byte;
    }
    start
}

fn next_word_boundary(text: &str, offset: usize) -> usize {
    let Some(suffix) = text.get(offset..) else {
        return offset;
    };
    let mut rel = 0usize;
    let mut seen_non_ws = false;
    for (byte, ch) in suffix.char_indices() {
        if ch.is_whitespace() {
            seen_non_ws = true;
            rel = byte + ch.len_utf8();
        } else if seen_non_ws {
            return offset + byte;
        } else {
            rel = byte + ch.len_utf8();
        }
    }
    offset + rel
}

fn word_start_at(text: &str, offset: usize) -> usize {
    let Some(prefix) = text.get(..offset) else {
        return offset;
    };
    let mut start = offset;
    for (byte, ch) in prefix.char_indices().rev() {
        if !ch.is_alphanumeric() {
            break;
        }
        start = byte;
    }
    start
}

fn word_end_at(text: &str, offset: usize) -> usize {
    let Some(suffix) = text.get(offset..) else {
        return offset;
    };
    let mut end = offset;
    for (byte, ch) in suffix.char_indices() {
        if !ch.is_alphanumeric() {
            break;
        }
        end = offset + byte + ch.len_utf8();
    }
    end
}

const fn story_id_to_text_story(story: StoryId) -> TextStory {
    match story {
        StoryId::Body | StoryId::Comments => TextStory::Body,
        StoryId::Header(page) => TextStory::Header { page },
        StoryId::Footer(page) => TextStory::Footer { page },
        StoryId::Footnotes => TextStory::Footnotes,
        StoryId::Endnotes => TextStory::Endnotes,
        StoryId::TextBox(number) => TextStory::TextBox { page: 0, number },
        StoryId::Frame(number) => TextStory::Frame { page: 0, number },
    }
}

const fn text_story_to_story_id(story: TextStory) -> StoryId {
    match story {
        TextStory::Body => StoryId::Body,
        TextStory::Header { page } => StoryId::Header(page),
        TextStory::Footer { page } => StoryId::Footer(page),
        TextStory::Footnotes => StoryId::Footnotes,
        TextStory::Endnotes => StoryId::Endnotes,
        TextStory::TextBox { number, .. } => StoryId::TextBox(number),
        TextStory::Frame { number, .. } => StoryId::Frame(number),
    }
}
