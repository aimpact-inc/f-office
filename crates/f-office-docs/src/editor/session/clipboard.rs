//! The commands of the clipboard: copy, cut, copy a link's address, and paste with or without
//! the copied formatting.

use f_office::transaction::{Edit, Fragment};

use super::{EditorSession, inserted, is_empty};
use crate::editor::commands::{CommandOutcome, EditorCommand};
use crate::editor::{EditRefusal, SourceHost};

/// Whether the commands of the clipboard run `cmd`.
pub(super) const fn handles(cmd: &EditorCommand) -> bool {
    matches!(
        cmd,
        EditorCommand::Copy
            | EditorCommand::CopyLink
            | EditorCommand::Cut
            | EditorCommand::Paste(_)
            | EditorCommand::PasteTextOnly(_)
    )
}

impl<H: SourceHost> EditorSession<H> {
    pub(super) fn dispatch_clipboard(
        &mut self,
        cmd: EditorCommand,
    ) -> Result<CommandOutcome, EditRefusal> {
        match cmd {
            EditorCommand::Copy => self.copy(false),
            EditorCommand::Cut => self.copy(true),
            EditorCommand::CopyLink => {
                Ok(self
                    .selection_format()
                    .active_link_url
                    .map_or(CommandOutcome::NoOp, |url| CommandOutcome::Clipboard {
                        payload: Fragment::plain(url),
                        mutated: false,
                    }))
            }
            EditorCommand::Paste(fragment) => self.paste(fragment, false),
            EditorCommand::PasteTextOnly(fragment) => self.paste(fragment, true),
            _ => Ok(CommandOutcome::NoOp),
        }
    }

    /// Copies the selection, and deletes it for `cut` in one step of the history.
    fn copy(&mut self, cut: bool) -> Result<CommandOutcome, EditRefusal> {
        let range = self.selection_range();
        if is_empty(range) {
            return Ok(CommandOutcome::NoOp);
        }
        let payload = self.source().copy(range)?;
        if cut {
            self.commit_to_caret(&[Edit::ReplaceText {
                range,
                text: String::new(),
            }])?;
        }
        Ok(CommandOutcome::Clipboard {
            payload,
            mutated: cut,
        })
    }

    /// Puts `fragment` in place of the selection: its paragraphs and runs with their
    /// formatting, or for `text_only` its plain text with the formatting of the place. Plain
    /// text takes the formatting that the caret holds for typed text on top of it.
    fn paste(
        &mut self,
        fragment: Fragment,
        text_only: bool,
    ) -> Result<CommandOutcome, EditRefusal> {
        let range = self.selection_range();
        let plain = text_only || (fragment.ooxml.is_empty() && fragment.html.is_empty());
        let formats = plain && !self.pending.is_empty() && !fragment.plain_text.is_empty();
        let mut edits = vec![Edit::Paste {
            range,
            fragment,
            text_only,
        }];
        if formats {
            edits.push(Edit::SetRunProperties {
                range: inserted(range),
                properties: self.pending.clone(),
            });
        }
        let outcome = self.commit_to_caret(&edits);
        self.pending.clear();
        outcome
    }
}
