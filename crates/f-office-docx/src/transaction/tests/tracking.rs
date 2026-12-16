//! Tests of the tracking policy of a source: the switch of tracked changes in the settings part,
//! turned on and off by an edit and in a settings part that the edit makes; an edit of the
//! content refused while the document tracks its changes and the source has no revision author;
//! and the edits that change no content, which need none.

use super::super::{
    BuiltInStyle, Edit, EditPosition, EditRange, HistoryMode, Refusal, SourceDocument,
};
use super::package::{all_paragraphs, apply_checked, open, part_text, word_package};
use crate::testing::WordParts;
use crate::text_source::Affinity;

/// A package whose settings part holds `settings`, with a paragraph of text.
fn with_settings(settings: &str) -> Vec<u8> {
    word_package("<w:p><w:r><w:t>Part one</w:t></w:r></w:p>", |builder| {
        builder.word_part(
            "rIdSettings",
            "settings",
            "settings.xml",
            "settings",
            settings,
        )
    })
}

/// The edit that types `text` at the start of the first paragraph of `source`.
fn typed(source: &SourceDocument, text: &str) -> Edit {
    Edit::ReplaceText {
        range: EditRange::caret(EditPosition::new(
            all_paragraphs(source)[0],
            0,
            Affinity::After,
        )),
        text: text.to_owned(),
    }
}

#[test]
fn a_document_that_tracks_its_changes_needs_a_revision_author_for_an_edit() {
    let original = with_settings("<w:trackRevisions/>");
    let mut source = open(&original);
    assert!(source.tracks_revisions());
    let before = source.main().to_bytes();
    let edit = typed(&source, "New ");
    assert_eq!(
        source.apply(std::slice::from_ref(&edit), None, HistoryMode::New),
        Err(Refusal::MissingRevisionAuthor)
    );
    source.set_revision_author(Some(" ".to_owned()));
    assert_eq!(
        source.apply(&[edit], None, HistoryMode::New),
        Err(Refusal::MissingRevisionAuthor)
    );
    assert_eq!(source.main().to_bytes(), before);
    assert!(!source.can_undo());
}

#[test]
fn an_edit_without_a_tracked_form_is_refused_while_the_document_tracks_its_changes() {
    let original = with_settings("<w:trackRevisions/>");
    let mut source = open(&original);
    source.set_revision_author(Some("Alice".to_owned()));
    assert_eq!(source.revision_author(), Some("Alice"));
    let edit = typed(&source, "New ");
    assert_eq!(
        source.apply(&[edit], None, HistoryMode::New),
        Err(Refusal::UntrackedEdit)
    );
}

#[test]
fn a_switch_whose_value_turns_it_off_lets_edits_change_the_content_untracked() {
    for off in ["0", "false"] {
        let original = with_settings(&format!(r#"<w:trackRevisions w:val="{off}"/>"#));
        let applied = apply_checked(&original, |source| {
            assert!(!source.tracks_revisions());
            vec![typed(source, "New ")]
        });
        assert_eq!(applied.source.plain_text(None), "New Part one");
    }
}

#[test]
fn the_switch_goes_in_its_place_among_the_settings_and_leaves_again() {
    let settings = concat!(
        r#"<w:zoom w:percent="100"/><w:proofState w:spelling="clean"/>"#,
        r#"<w:defaultTabStop w:val="720"/>"#,
    );
    let original = with_settings(settings);
    let applied = apply_checked(&original, |_| vec![Edit::SetTrackRevisions { on: true }]);
    assert!(applied.source.tracks_revisions());
    let written = part_text(&applied.bytes, "word/settings.xml").unwrap();
    assert!(
        written.contains(
            r#"<w:proofState w:spelling="clean"/><w:trackRevisions/><w:defaultTabStop w:val="720"/>"#
        ),
        "{written}"
    );
    let applied = apply_checked(&applied.bytes, |_| {
        vec![Edit::SetTrackRevisions { on: false }]
    });
    assert!(!applied.source.tracks_revisions());
    let written = part_text(&applied.bytes, "word/settings.xml").unwrap();
    assert!(written.contains(settings), "{written}");
}

#[test]
fn a_switch_that_is_off_is_turned_on_in_its_place() {
    let original = with_settings(r#"<w:zoom w:percent="100"/><w:trackRevisions w:val="0"/>"#);
    let applied = apply_checked(&original, |_| vec![Edit::SetTrackRevisions { on: true }]);
    let written = part_text(&applied.bytes, "word/settings.xml").unwrap();
    assert!(
        written.contains(r#"<w:zoom w:percent="100"/><w:trackRevisions/>"#),
        "{written}"
    );
}

#[test]
fn the_switch_makes_a_settings_part_when_the_package_has_none() {
    let original = word_package("<w:p><w:r><w:t>Part one</w:t></w:r></w:p>", |builder| {
        builder
    });
    let applied = apply_checked(&original, |source| {
        assert!(!source.tracks_revisions());
        vec![Edit::SetTrackRevisions { on: true }]
    });
    assert!(applied.source.tracks_revisions());
    let settings = part_text(&applied.bytes, "word/settings.xml").unwrap();
    assert!(settings.contains("<w:trackRevisions/>"), "{settings}");
    let relationships = part_text(&applied.bytes, "word/_rels/document.xml.rels").unwrap();
    assert!(
        relationships.contains(r#"Target="settings.xml""#),
        "{relationships}"
    );
    let types = part_text(&applied.bytes, "[Content_Types].xml").unwrap();
    assert!(
        types.contains(r#"PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml""#),
        "{types}"
    );
}

#[test]
fn edits_after_the_switch_in_one_transaction_are_tracked() {
    let original = with_settings(r#"<w:zoom w:percent="100"/>"#);
    let mut source = open(&original);
    let edit = typed(&source, "New ");
    assert_eq!(
        source.apply(
            &[Edit::SetTrackRevisions { on: true }, edit],
            None,
            HistoryMode::New
        ),
        Err(Refusal::MissingRevisionAuthor)
    );
    assert!(!source.tracks_revisions());
}

#[test]
fn a_style_definition_and_the_switch_change_no_content_and_need_no_author() {
    let original = with_settings("<w:trackRevisions/>");
    let applied = apply_checked(&original, |_| {
        vec![
            Edit::AddStyle {
                style: BuiltInStyle::Title,
            },
            Edit::SetTrackRevisions { on: false },
        ]
    });
    assert!(!applied.source.tracks_revisions());
    let styles = part_text(&applied.bytes, "word/styles.xml").unwrap();
    assert!(styles.contains(r#"w:styleId="Title""#), "{styles}");
}

#[test]
fn an_undo_keeps_the_revision_author() {
    let original = with_settings(r#"<w:zoom w:percent="100"/>"#);
    let mut source = open(&original);
    source.set_revision_author(Some("Alice".to_owned()));
    source
        .apply(
            &[Edit::SetTrackRevisions { on: true }],
            None,
            HistoryMode::New,
        )
        .unwrap();
    assert!(source.tracks_revisions());
    source.undo().unwrap();
    assert!(!source.tracks_revisions());
    assert_eq!(source.revision_author(), Some("Alice"));
}
