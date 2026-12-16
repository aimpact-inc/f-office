//! Tests of the tracking policy of a source: the switch of tracked changes in the settings part,
//! turned on and off by an edit and in a settings part that the edit makes; an edit of the
//! content refused while the document tracks its changes and the source has no revision author,
//! or while the edit has no tracked form; the edits that change no content, which need none;
//! and the tracked form of an edit of text, its deletions and its insertion.

use std::ops::Range;

use f_office_opc::{Limits, Package};

use super::super::{
    BreakKind, BuiltInStyle, Edit, EditPosition, EditRange, HistoryMode, Refusal, SourceDocument,
};
use super::package::{
    all_paragraphs, apply_checked, apply_checked_by, body, open, part_text, word_package,
};
use crate::revisions::MarkupMode;
use crate::testing::WordParts;
use crate::text_source::Affinity;
use crate::{Options, PreparedDocx};

/// The revision author of the tests' tracked edits.
const AUTHOR: &str = "Alice";

/// A package whose settings part holds `settings`, with a paragraph of text.
fn with_settings(settings: &str) -> Vec<u8> {
    package("<w:p><w:r><w:t>Part one</w:t></w:r></w:p>", settings)
}

/// A package whose body is `body` and whose settings part holds `settings`.
fn package(body: &str, settings: &str) -> Vec<u8> {
    word_package(body, |builder| {
        builder.word_part(
            "rIdSettings",
            "settings",
            "settings.xml",
            "settings",
            settings,
        )
    })
}

/// A package that tracks its changes, whose body is `body`.
fn tracking(body: &str) -> Vec<u8> {
    package(body, "<w:trackRevisions/>")
}

/// The range of the bytes `bytes` of the text of the paragraph `index` of `source`.
fn range(source: &SourceDocument, index: usize, bytes: Range<usize>) -> EditRange {
    let paragraph = all_paragraphs(source)[index];
    EditRange::new(
        EditPosition::new(paragraph, bytes.start, Affinity::After),
        EditPosition::new(paragraph, bytes.end, Affinity::Before),
    )
}

/// The edit that puts `text` in place of the bytes `bytes` of the first paragraph of `source`.
fn replaced(source: &SourceDocument, bytes: Range<usize>, text: &str) -> Edit {
    Edit::ReplaceText {
        range: range(source, 0, bytes),
        text: text.to_owned(),
    }
}

/// The body of `original` after the edit that `edit` gives, by the revision author, as
/// [`apply_checked_by`] checks it, with the text of its first paragraph and the offset of the
/// caret after the edit.
fn tracked(original: &[u8], edit: impl FnOnce(&SourceDocument) -> Edit) -> (String, String, usize) {
    let applied = apply_checked_by(original, Some(AUTHOR), |source| vec![edit(source)]);
    let caret = applied.commit.selection.unwrap().end.offset;
    let paragraph = all_paragraphs(&applied.source)[0];
    let text = applied.source.text(paragraph).unwrap().text().to_owned();
    (body(&applied.source), text, caret)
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
    source.set_revision_author(Some(AUTHOR.to_owned()));
    assert_eq!(source.revision_author(), Some(AUTHOR));
    let edit = Edit::InsertBreak {
        at: EditPosition::new(all_paragraphs(&source)[0], 4, Affinity::Before),
        kind: BreakKind::Page,
    };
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
fn the_switch_is_off_for_each_value_of_st_on_off_that_turns_it_off() {
    for (value, on) in [
        ("0", false),
        ("false", false),
        ("off", false),
        ("1", true),
        ("true", true),
        ("on", true),
    ] {
        let source = open(&with_settings(&format!(
            r#"<w:trackRevisions w:val="{value}"/>"#
        )));
        assert_eq!(source.tracks_revisions(), on, "{value}");
    }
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

#[test]
fn typed_text_is_an_insertion_of_the_revision_author() {
    let original = tracking("<w:p><w:r><w:t>Part one</w:t></w:r></w:p>");
    let (body, text, caret) = tracked(&original, |source| typed(source, "New "));
    assert!(
        body.contains(concat!(
            r#"w:author="Alice"><w:r><w:t xml:space="preserve">New </w:t></w:r></w:ins>"#,
            "<w:r><w:t>Part one</w:t></w:r>"
        )),
        "{body}"
    );
    assert_eq!((text.as_str(), caret), ("New Part one", 4));
}

#[test]
fn text_typed_over_a_selection_goes_after_the_selection_marked_deleted() {
    let original = tracking("<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Part one</w:t></w:r></w:p>");
    let (body, text, caret) = tracked(&original, |source| replaced(source, 5..8, "two"));
    let kept = r#"<w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">Part </w:t></w:r>"#;
    let deleted =
        r#"w:author="Alice"><w:r><w:rPr><w:b/></w:rPr><w:delText>one</w:delText></w:r></w:del>"#;
    let inserted = r#"w:author="Alice"><w:r><w:rPr><w:b/></w:rPr><w:t>two</w:t></w:r></w:ins>"#;
    let at = |markup: &str| {
        body.find(markup)
            .unwrap_or_else(|| panic!("{markup}: {body}"))
    };
    assert!(
        at(kept) < at(deleted) && at(deleted) < at(inserted),
        "{body}"
    );
    assert_eq!((text.as_str(), caret), ("Part onetwo", 11));
}

#[test]
fn the_deletion_takes_its_number_before_the_insertion() {
    let original = tracking(concat!(
        "<w:p><w:r><w:t>Part one</w:t></w:r>",
        r#"<w:ins w:id="4" w:author="Bob"><w:r><w:t>s</w:t></w:r></w:ins></w:p>"#
    ));
    let (body, _, _) = tracked(&original, |source| replaced(source, 5..8, "two"));
    assert!(
        body.contains(r#"<w:del w:id="5" w:author="Alice">"#),
        "{body}"
    );
    assert!(
        body.contains(r#"<w:ins w:id="6" w:author="Alice">"#),
        "{body}"
    );
}

#[test]
fn text_of_an_insertion_of_the_revision_author_goes_when_it_is_deleted() {
    let original = tracking(concat!(
        r#"<w:p><w:r><w:t xml:space="preserve">Part </w:t></w:r>"#,
        r#"<w:ins w:id="7" w:author="Alice"><w:r><w:t>new</w:t></w:r></w:ins>"#,
        r#"<w:r><w:t xml:space="preserve"> one</w:t></w:r></w:p>"#
    ));
    let (body, text, caret) = tracked(&original, |source| replaced(source, 5..8, ""));
    assert!(!body.contains("w:ins") && !body.contains("w:del"), "{body}");
    assert_eq!((text.as_str(), caret), ("Part  one", 5));
}

#[test]
fn text_of_an_insertion_of_another_author_is_marked_deleted_in_it() {
    let original =
        tracking(r#"<w:p><w:ins w:id="7" w:author="Bob"><w:r><w:t>new</w:t></w:r></w:ins></w:p>"#);
    let (body, text, caret) = tracked(&original, |source| replaced(source, 0..3, ""));
    assert!(
        body.contains(concat!(
            r#"<w:ins w:id="7" w:author="Bob"><w:del w:id="8" w:author="Alice">"#,
            "<w:r><w:delText>new</w:delText></w:r></w:del></w:ins>"
        )),
        "{body}"
    );
    assert_eq!((text.as_str(), caret), ("new", 3));
}

#[test]
fn a_typed_tab_and_line_break_are_written_as_their_elements() {
    let original = tracking("<w:p><w:r><w:t>Part one</w:t></w:r></w:p>");
    let (body, text, _) = tracked(&original, |source| typed(source, "a\tb\nc"));
    assert!(
        body.contains("<w:r><w:t>a</w:t><w:tab/><w:t>b</w:t><w:br/><w:t>c</w:t></w:r></w:ins>"),
        "{body}"
    );
    assert_eq!(text, "a\tb\ncPart one");
}

#[test]
fn text_typed_into_an_empty_paragraph_takes_the_properties_of_its_mark() {
    let original = tracking(
        r#"<w:p><w:pPr><w:rPr><w:ins w:id="2" w:author="Bob"/><w:b/></w:rPr></w:pPr></w:p>"#,
    );
    let (body, text, caret) = tracked(&original, |source| typed(source, "New"));
    assert!(
        body.contains(
            r#"w:author="Alice"><w:r><w:rPr><w:b/></w:rPr><w:t>New</w:t></w:r></w:ins></w:p>"#
        ),
        "{body}"
    );
    assert_eq!((text.as_str(), caret), ("New", 3));
}

#[test]
fn text_typed_after_a_tab_goes_beside_its_run() {
    let original = tracking("<w:p><w:r><w:t>a</w:t><w:tab/></w:r></w:p>");
    let (body, text, caret) = tracked(&original, |source| Edit::ReplaceText {
        range: EditRange::caret(EditPosition::new(
            all_paragraphs(source)[0],
            2,
            Affinity::Before,
        )),
        text: "b".to_owned(),
    });
    assert!(
        body.contains(r"<w:r><w:t>a</w:t><w:tab/></w:r><w:ins w:id="),
        "{body}"
    );
    assert_eq!((text.as_str(), caret), ("a\tb", 3));
}

#[test]
fn text_typed_at_the_end_of_deleted_text_goes_after_its_deletion() {
    let original = tracking(concat!(
        r#"<w:p><w:r><w:t xml:space="preserve">Part </w:t></w:r>"#,
        r#"<w:del w:id="3" w:author="Bob"><w:r><w:delText>old</w:delText></w:r></w:del></w:p>"#
    ));
    let (body, text, caret) = tracked(&original, |source| Edit::ReplaceText {
        range: EditRange::caret(EditPosition::new(
            all_paragraphs(source)[0],
            8,
            Affinity::Before,
        )),
        text: "new".to_owned(),
    });
    assert!(
        body.contains(concat!(
            "<w:delText>old</w:delText></w:r></w:del>",
            r#"<w:ins w:id="4" w:author="Alice"><w:r><w:t>new</w:t></w:r></w:ins></w:p>"#
        )),
        "{body}"
    );
    assert_eq!((text.as_str(), caret), ("Part oldnew", 11));
}

#[test]
fn a_tracked_edit_refuses_deleted_text_elements_and_other_paragraphs() {
    let original = tracking(concat!(
        r#"<w:p><w:r><w:t>a</w:t><w:tab/><w:t>b</w:t></w:r>"#,
        r#"<w:del w:id="3" w:author="Bob"><w:r><w:delText>old</w:delText></w:r></w:del></w:p>"#,
        "<w:p><w:r><w:t>two</w:t></w:r></w:p>"
    ));
    let mut source = open(&original);
    source.set_revision_author(Some(AUTHOR.to_owned()));
    let before = source.main().to_bytes();
    let across = EditRange::new(range(&source, 0, 1..1).start, range(&source, 1, 1..1).end);
    for (edit, refusal) in [
        (replaced(&source, 0..3, ""), Refusal::UntrackedEdit),
        (replaced(&source, 3..6, "x"), Refusal::NotEditable),
        (
            Edit::ReplaceText {
                range: across,
                text: String::new(),
            },
            Refusal::UntrackedEdit,
        ),
    ] {
        assert_eq!(source.apply(&[edit], None, HistoryMode::New), Err(refusal));
    }
    assert_eq!(source.main().to_bytes(), before);
}

/// The source of the package `bytes` in the view of the text with every change accepted.
fn open_accepted(bytes: &[u8]) -> SourceDocument {
    let package = Package::open(bytes, &Limits::default()).unwrap();
    let mut options = Options::base();
    options.markup_mode = MarkupMode::NoMarkup;
    PreparedDocx::open(package, &options)
        .unwrap()
        .source_document()
        .unwrap()
}

#[test]
fn the_caret_goes_after_the_new_text_in_the_view_with_every_change_accepted() {
    let original = tracking("<w:p><w:r><w:t>Part one</w:t></w:r></w:p>");
    let mut source = open_accepted(&original);
    source.set_revision_author(Some(AUTHOR.to_owned()));
    let edit = replaced(&source, 5..8, "three");
    let commit = source.apply(&[edit], None, HistoryMode::New).unwrap();
    let paragraph = all_paragraphs(&source)[0];
    assert_eq!(source.text(paragraph).unwrap().text(), "Part three");
    assert_eq!(commit.selection.unwrap().end.offset, 10);
    let main = String::from_utf8(source.main().to_bytes()).unwrap();
    assert!(main.contains("<w:delText>one</w:delText>"), "{main}");
}
