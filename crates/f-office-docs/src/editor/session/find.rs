//! Find and Replace: the matches of the query in the current version, the steps from one match
//! to the next, and the replacements of one match or of all of them in one step of the history.

use std::cmp::Ordering;

use f_office::transaction::{
    Affinity, BlockChange, ChangeSet, Edit, EditPosition, EditRange, HistoryMode,
};

use super::{EditorSession, Find};
use crate::editor::commands::{CommandOutcome, EditorCommand, UiDialog};
use crate::editor::{EditRefusal, Selection, SourceHost};

/// Whether the commands of Find and Replace run `cmd`.
pub(super) const fn handles(cmd: &EditorCommand) -> bool {
    matches!(
        cmd,
        EditorCommand::SetFindQuery(_)
            | EditorCommand::FindNext
            | EditorCommand::FindPrevious
            | EditorCommand::ReplaceCurrent(_)
            | EditorCommand::ReplaceAll(_)
            | EditorCommand::CloseFind
    )
}

impl<H: SourceHost> EditorSession<H> {
    pub(super) fn dispatch_find(
        &mut self,
        cmd: EditorCommand,
    ) -> Result<CommandOutcome, EditRefusal> {
        match cmd {
            EditorCommand::SetFindQuery(query) => {
                self.find.query = Some(query);
                self.refresh_matches();
                let from = self.selection_range().start;
                let source = self.source();
                let first = self
                    .find
                    .matches
                    .iter()
                    .position(|found| source.order(found.start, from) != Ordering::Less)
                    .or_else(|| (!self.find.matches.is_empty()).then_some(0));
                self.select_match(first);
                Ok(CommandOutcome::SelectionChanged)
            }
            EditorCommand::FindNext => Ok(self.step_match(true)),
            EditorCommand::FindPrevious => Ok(self.step_match(false)),
            EditorCommand::ReplaceCurrent(replacement) => self.replace_current(replacement),
            EditorCommand::ReplaceAll(replacement) => self.replace_all(&replacement),
            EditorCommand::CloseFind => {
                self.find = Find::default();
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

    /// Finds the matches of the query again in the current version.
    fn refresh_matches(&mut self) {
        self.find.matches = match &self.find.query {
            Some(query) => self.source().find(query, None),
            None => Vec::new(),
        };
    }

    /// Finds the matches of the query again after a commit that made `changes`: in each
    /// paragraph whose content it changed, keeping the matches of every other paragraph, whose
    /// text it left as it was; in the whole body when it added or removed an element or changed
    /// one that is no paragraph of the body.
    fn refresh_matches_after(&mut self, changes: &ChangeSet) {
        let Some(edited) = self.changed_paragraphs(changes) else {
            self.refresh_matches();
            return;
        };
        let mut matches = std::mem::take(&mut self.find.matches);
        match &self.find.query {
            Some(query) => {
                let source = self.source();
                matches.retain(|found| {
                    edited
                        .iter()
                        .all(|whole| whole.start.paragraph != found.start.paragraph)
                });
                for whole in edited {
                    let at = matches.partition_point(|other| {
                        source.order(other.start, whole.start) == Ordering::Less
                    });
                    matches.splice(at..at, source.find(query, Some(whole)));
                }
            }
            None => matches.clear(),
        }
        self.find.matches = matches;
    }

    /// The range of the whole text of each paragraph whose content `changes` changed; none when
    /// they add or remove an element or change one that is no paragraph of the body.
    fn changed_paragraphs(&self, changes: &ChangeSet) -> Option<Vec<EditRange>> {
        let source = self.source();
        changes
            .blocks
            .iter()
            .map(|change| {
                let BlockChange::Changed { node } = *change else {
                    return None;
                };
                let end = source.text(node).ok()?.text().len();
                let whole = EditRange::new(
                    EditPosition::new(node, 0, Affinity::After),
                    EditPosition::new(node, end, Affinity::Before),
                );
                source.paragraphs_of(whole).ok().map(|_| whole)
            })
            .collect()
    }

    /// Makes the match `index` current and selects it; without an index, no match is current.
    fn select_match(&mut self, index: Option<usize>) {
        let found = index.and_then(|index| self.find.matches.get(index).copied());
        self.find.current = found.and(index);
        if let Some(found) = found {
            self.selection = Selection::of(found);
            self.pending.clear();
        }
    }

    /// Selects the next match, or the previous one, wrapping around the ends of the body.
    fn step_match(&mut self, forward: bool) -> CommandOutcome {
        let count = self.find.matches.len();
        if count == 0 {
            self.find.current = None;
            return CommandOutcome::NoOp;
        }
        let next = match (self.find.current, forward) {
            (Some(index), true) => (index + 1) % count,
            (Some(index), false) => (index + count - 1) % count,
            (None, true) => 0,
            (None, false) => count - 1,
        };
        self.select_match(Some(next));
        CommandOutcome::SelectionChanged
    }

    /// Puts `replacement` in place of the current match and selects the match after it.
    fn replace_current(&mut self, replacement: String) -> Result<CommandOutcome, EditRefusal> {
        let Some(index) = self.find.current else {
            return Ok(CommandOutcome::NoOp);
        };
        let Some(range) = self.find.matches.get(index).copied() else {
            return Ok(CommandOutcome::NoOp);
        };
        self.selection = Selection::of(range);
        let commit = self.commit(
            &[Edit::ReplaceText {
                range,
                text: replacement,
            }],
            HistoryMode::New,
        )?;
        self.caret_after(&commit);
        self.refresh_matches_after(&commit.changes);
        let next = (!self.find.matches.is_empty()).then(|| index % self.find.matches.len());
        self.select_match(next);
        Ok(self.changed())
    }

    /// Puts `replacement` in place of every match, in one transaction, and keeps the caret near
    /// its current position (mapped through the transaction's position map).
    fn replace_all(&mut self, replacement: &str) -> Result<CommandOutcome, EditRefusal> {
        self.refresh_matches();
        let edits: Vec<Edit> = self
            .find
            .matches
            .iter()
            .map(|&range: &EditRange| Edit::ReplaceText {
                range,
                text: replacement.to_owned(),
            })
            .collect();
        if edits.is_empty() {
            return Ok(CommandOutcome::Replaced { count: 0 });
        }
        let before_focus = self.selection.focus;
        let commit = self.commit(&edits, HistoryMode::New)?;
        let mapped = commit.positions.map(before_focus);
        self.selection = Selection::caret(mapped);
        self.refresh_matches();
        self.find.current = None;
        Ok(CommandOutcome::Replaced { count: edits.len() })
    }
}
