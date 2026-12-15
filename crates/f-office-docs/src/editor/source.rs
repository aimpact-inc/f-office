//! The owner of the one editable source of the document that an editor session edits: the
//! session reads the current version through it and hands it the edits of each command, so that
//! the document has one writer. The source document is its own owner in the session's tests; in
//! an editor, the layout engine is, so that each transaction is laid out as it commits.

use f_office::transaction::{Commit, Edit, EditRange, HistoryMode, Refusal, SourceDocument};

use super::EditRefusal;

/// The owner of the source document that an editor session edits.
pub trait SourceHost {
    /// Why a transaction, an undo or a redo gave no new version, which the session gives its
    /// caller as an edit refusal.
    type Failure: std::error::Error + Into<EditRefusal>;

    /// The current version of the source.
    fn source(&self) -> &SourceDocument;

    /// Runs `edits` as one transaction on the source, with `selection` the selection before it,
    /// recorded in the history as `mode` says.
    ///
    /// # Errors
    ///
    /// Returns the host's failure when the transaction refuses an edit, and then changes
    /// nothing.
    fn apply(
        &mut self,
        edits: &[Edit],
        selection: Option<EditRange>,
        mode: HistoryMode,
    ) -> Result<Commit, Self::Failure>;

    /// Makes the version before the last transaction current again; `None` when no
    /// transaction is left to undo.
    ///
    /// # Errors
    ///
    /// Returns the host's failure when it cannot make the version current.
    fn undo(&mut self) -> Result<Option<Commit>, Self::Failure>;

    /// Makes the version after the last undone transaction current again; `None` when no
    /// undone transaction is left.
    ///
    /// # Errors
    ///
    /// Returns the host's failure when it cannot make the version current.
    fn redo(&mut self) -> Result<Option<Commit>, Self::Failure>;

    /// Shows `edits`, run on the committed version, as the composition of an input method, in
    /// place of the composition that the source showed, with no new version and no step of the
    /// history ([`SourceDocument::compose`]).
    ///
    /// # Errors
    ///
    /// Returns the host's failure when the composition refuses an edit, and then changes
    /// nothing.
    fn compose(&mut self, edits: &[Edit]) -> Result<Commit, Self::Failure>;

    /// Takes back the composition that the source shows ([`SourceDocument::end_composition`]);
    /// `None` when it shows none.
    ///
    /// # Errors
    ///
    /// Returns the host's failure when it cannot show the committed version.
    fn end_composition(&mut self) -> Result<Option<Commit>, Self::Failure>;
}

impl SourceHost for SourceDocument {
    type Failure = Refusal;

    fn source(&self) -> &SourceDocument {
        self
    }

    fn apply(
        &mut self,
        edits: &[Edit],
        selection: Option<EditRange>,
        mode: HistoryMode,
    ) -> Result<Commit, Refusal> {
        Self::apply(self, edits, selection, mode)
    }

    fn undo(&mut self) -> Result<Option<Commit>, Refusal> {
        Ok(Self::undo(self))
    }

    fn redo(&mut self) -> Result<Option<Commit>, Refusal> {
        Ok(Self::redo(self))
    }

    fn compose(&mut self, edits: &[Edit]) -> Result<Commit, Refusal> {
        Self::compose(self, edits)
    }

    fn end_composition(&mut self) -> Result<Option<Commit>, Refusal> {
        Ok(Self::end_composition(self))
    }
}

#[cfg(test)]
mod tests {
    use f_office::transaction::{
        Affinity, Edit, EditPosition, EditRange, HistoryMode, NodeKey, SourceDocument,
    };
    use f_office::{BlankDocument, Options, PreparedDocument, blank_document};

    use super::SourceHost;

    /// The source of a blank document.
    fn blank_source() -> SourceDocument {
        let bytes = blank_document(&BlankDocument::default()).unwrap();
        PreparedDocument::open(&bytes, &Options::default())
            .unwrap()
            .source_document()
            .unwrap()
    }

    /// The first paragraph of the body of `source`.
    fn first_paragraph(source: &SourceDocument) -> NodeKey {
        source.paragraphs()[0]
    }

    #[test]
    fn a_source_document_is_its_own_host_with_undo_and_redo() {
        let mut host = blank_source();
        let paragraph = first_paragraph(&host);
        let at = EditPosition::new(paragraph, 0, Affinity::After);
        let commit = SourceHost::apply(
            &mut host,
            &[Edit::ReplaceText {
                range: EditRange::caret(at),
                text: "Hello".to_owned(),
            }],
            None,
            HistoryMode::New,
        )
        .unwrap();
        assert_eq!(commit.changes.text.len(), 1);
        assert_eq!(host.source().text(paragraph).unwrap().text(), "Hello");
        assert!(SourceHost::undo(&mut host).unwrap().is_some());
        assert_eq!(host.source().text(paragraph).unwrap().text(), "");
        assert!(SourceHost::redo(&mut host).unwrap().is_some());
        assert_eq!(host.source().text(paragraph).unwrap().text(), "Hello");
    }
}
